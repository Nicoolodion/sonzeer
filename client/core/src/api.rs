//! HTTP layer: one reqwest client per profile, bearer injection, 401 retry
//! through the single-flight [`AuthManager`].
//!
//! Request and response bodies are JSON values so the Tauri command can pass
//! them through untouched. Tokens are added here and never returned to the
//! caller.

use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use url::Url;

use crate::auth::{AuthManager, TokenRefresher, TokenResponse};
use crate::error::ApiError;
use crate::profiles::ProfileUser;

pub const SERVER_PASSWORD_HEADER: &str = "x-sonzeer-server-password";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApiResponse {
    pub status: u16,
    pub body: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConnectResponse {
    pub server_name: String,
    pub version: String,
    #[serde(default)]
    pub registration_enabled: bool,
    #[serde(default)]
    pub spotify_enabled: bool,
    #[serde(default)]
    pub password_ok: bool,
}

impl ConnectResponse {
    /// The signed-in user identity from a token response, for `profiles.json`.
    pub fn to_profile_user(user: &crate::auth::AuthUser) -> ProfileUser {
        ProfileUser {
            id: user.id.clone(),
            username: user.username.clone(),
            display_name: user.display_name.clone(),
            email: user.email.clone(),
            role: user.role.clone(),
        }
    }
}

/// Build a reqwest client with the plan's timeouts. Streaming and SSE use
/// their own clients without a total timeout.
pub fn build_http_client() -> Result<reqwest::Client, ApiError> {
    reqwest::Client::builder()
        .user_agent(format!("Sonzeer-Client/{}", env!("CARGO_PKG_VERSION")))
        .timeout(Duration::from_secs(30))
        .connect_timeout(Duration::from_secs(10))
        .gzip(true)
        .build()
        .map_err(|e| ApiError::network(format!("cannot build HTTP client: {e}")))
}

/// Client used by the audio engine. It has no total request timeout (a range
/// request can legitimately take a while on a slow link) but drops idle pooled
/// connections quickly so a socket closed by a reverse proxy is never reused
/// and left to hang until the connect timeout.
pub fn build_streaming_http_client() -> Result<reqwest::Client, ApiError> {
    reqwest::Client::builder()
        .user_agent(format!("Sonzeer-Client/{}", env!("CARGO_PKG_VERSION")))
        .connect_timeout(Duration::from_secs(10))
        .pool_idle_timeout(Duration::from_secs(20))
        .tcp_keepalive(Duration::from_secs(30))
        .build()
        .map_err(|e| ApiError::network(format!("cannot build streaming HTTP client: {e}")))
}

fn join(base_url: &str, path: &str) -> Result<Url, ApiError> {
    let base = base_url.trim_end_matches('/');
    let full = if path.starts_with('/') {
        format!("{base}{path}")
    } else {
        format!("{base}/{path}")
    };
    Url::parse(&full).map_err(|e| ApiError::network(format!("invalid URL: {e}")))
}

fn retry_after(headers: &reqwest::header::HeaderMap) -> Option<u64> {
    headers
        .get(reqwest::header::RETRY_AFTER)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.trim().parse::<u64>().ok())
}

async fn decode_error(response: reqwest::Response) -> ApiError {
    let status = response.status().as_u16();
    let retry = retry_after(response.headers());
    let body = response.bytes().await.unwrap_or_default();
    ApiError::from_response(status, &body, retry)
}

async fn decode_json(response: reqwest::Response) -> Result<Value, ApiError> {
    decode_json_with_status(response)
        .await
        .map(|(_, body)| body)
}

async fn decode_json_with_status(response: reqwest::Response) -> Result<(u16, Value), ApiError> {
    let status = response.status();
    if !status.is_success() {
        return Err(decode_error(response).await);
    }
    let code = status.as_u16();
    let bytes = response
        .bytes()
        .await
        .map_err(|e| ApiError::network(format!("cannot read response: {e}")))?;
    if bytes.is_empty() {
        return Ok((code, Value::Null));
    }
    let value = serde_json::from_slice(&bytes).map_err(|e| {
        ApiError::new(
            code,
            "invalid_response",
            "Unexpected response",
            format!("server did not return JSON: {e}"),
        )
    })?;
    Ok((code, value))
}

/// `TokenRefresher` backed by `POST /api/v1/auth/refresh`.
pub struct HttpRefresher {
    client: reqwest::Client,
    base_url: String,
}

impl HttpRefresher {
    pub fn new(client: reqwest::Client, base_url: impl Into<String>) -> Self {
        Self {
            client,
            base_url: base_url.into(),
        }
    }
}

#[async_trait]
impl TokenRefresher for HttpRefresher {
    async fn refresh(&self, refresh_token: &str) -> Result<TokenResponse, ApiError> {
        let url = join(&self.base_url, "/api/v1/auth/refresh")?;
        let response = self
            .client
            .post(url)
            .json(&json!({ "refresh_token": refresh_token }))
            .send()
            .await
            .map_err(|e| ApiError::network(format!("refresh failed: {e}")))?;
        let value = decode_json(response).await?;
        serde_json::from_value(value).map_err(|e| {
            ApiError::new(
                502,
                "invalid_response",
                "Unexpected response",
                e.to_string(),
            )
        })
    }
}

/// An authenticated API client for the active profile.
pub struct ApiClient {
    client: reqwest::Client,
    base_url: String,
    auth: Arc<AuthManager>,
    instance_password: Arc<tokio::sync::Mutex<Option<String>>>,
}

impl ApiClient {
    pub fn new(
        client: reqwest::Client,
        base_url: impl Into<String>,
        auth: Arc<AuthManager>,
    ) -> Self {
        Self {
            client,
            base_url: base_url.into(),
            auth,
            instance_password: Arc::new(tokio::sync::Mutex::new(None)),
        }
    }

    pub fn http(&self) -> &reqwest::Client {
        &self.client
    }

    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    pub fn auth(&self) -> &Arc<AuthManager> {
        &self.auth
    }

    pub async fn set_instance_password(&self, password: Option<String>) {
        *self.instance_password.lock().await = password;
    }

    /// Generic JSON request with a single refresh-and-retry on 401.
    pub async fn request(
        &self,
        method: &str,
        path: &str,
        query: Option<&[(String, String)]>,
        body: Option<&Value>,
    ) -> Result<ApiResponse, ApiError> {
        let access = self.auth.access_token().await?;
        match self
            .send(method, path, query, body, Some(&access), &[])
            .await
        {
            Err(error) if error.is_unauthorized() => {
                let refreshed = self.auth.refresh_after_unauthorized(&access).await?;
                self.send(method, path, query, body, Some(&refreshed), &[])
                    .await
            }
            other => other,
        }
    }

    /// Request with a small, explicit set of extra headers. Only non-secret
    /// headers are used today (`If-Match` for playlist reordering).
    pub async fn request_with_headers(
        &self,
        method: &str,
        path: &str,
        query: Option<&[(String, String)]>,
        body: Option<&Value>,
        headers: &[(String, String)],
    ) -> Result<ApiResponse, ApiError> {
        let access = self.auth.access_token().await?;
        match self
            .send(method, path, query, body, Some(&access), headers)
            .await
        {
            Err(error) if error.is_unauthorized() => {
                let refreshed = self.auth.refresh_after_unauthorized(&access).await?;
                self.send(method, path, query, body, Some(&refreshed), headers)
                    .await
            }
            other => other,
        }
    }

    async fn send(
        &self,
        method: &str,
        path: &str,
        query: Option<&[(String, String)]>,
        body: Option<&Value>,
        access: Option<&str>,
        headers: &[(String, String)],
    ) -> Result<ApiResponse, ApiError> {
        let mut url = join(&self.base_url, path)?;
        if let Some(pairs) = query {
            let mut qp = url.query_pairs_mut();
            for (k, v) in pairs {
                qp.append_pair(k, v);
            }
        }
        let verb = reqwest::Method::from_bytes(method.to_ascii_uppercase().as_bytes())
            .map_err(|_| ApiError::new(400, "bad_method", "Invalid method", method))?;
        let mut request = self.client.request(verb, url);
        if let Some(token) = access {
            request = request.bearer_auth(token);
        }
        if let Some(payload) = body {
            request = request.json(payload);
        }
        for (name, value) in headers {
            request = request.header(name, value);
        }
        let response = request
            .send()
            .await
            .map_err(|e| ApiError::network(format!("request failed: {e}")))?;
        let (status, body) = decode_json_with_status(response).await?;
        Ok(ApiResponse { status, body })
    }

    /// Fetch binary bytes (covers, artwork) with the same auth handling.
    pub async fn get_bytes(&self, path: &str) -> Result<Vec<u8>, ApiError> {
        let access = self.auth.access_token().await?;
        match self.get_bytes_once(path, &access).await {
            Err(error) if error.is_unauthorized() => {
                let refreshed = self.auth.refresh_after_unauthorized(&access).await?;
                self.get_bytes_once(path, &refreshed).await
            }
            other => other,
        }
    }

    async fn get_bytes_once(&self, path: &str, access: &str) -> Result<Vec<u8>, ApiError> {
        let url = join(&self.base_url, path)?;
        let response = self
            .client
            .get(url)
            .bearer_auth(access)
            .send()
            .await
            .map_err(|e| ApiError::network(format!("download failed: {e}")))?;
        let status = response.status();
        if !status.is_success() {
            return Err(decode_error(response).await);
        }
        let bytes = response
            .bytes()
            .await
            .map_err(|e| ApiError::network(format!("read failed: {e}")))?;
        Ok(bytes.to_vec())
    }

    // -- Session-less endpoints ---------------------------------------------

    async fn apply_password(&self, request: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
        let password = self.instance_password.lock().await.clone();
        match password {
            Some(password) => request.header(SERVER_PASSWORD_HEADER, password),
            None => request,
        }
    }

    pub async fn connect(&self) -> Result<ConnectResponse, ApiError> {
        let url = join(&self.base_url, "/api/v1/connect")?;
        let request = self.apply_password(self.client.post(url)).await;
        let response = request
            .send()
            .await
            .map_err(|e| ApiError::network(format!("connect failed: {e}")))?;
        let value = decode_json(response).await?;
        serde_json::from_value(value).map_err(|e| {
            ApiError::new(
                502,
                "invalid_response",
                "Unexpected response",
                e.to_string(),
            )
        })
    }

    pub async fn login(&self, username: &str, password: &str) -> Result<TokenResponse, ApiError> {
        let url = join(&self.base_url, "/api/v1/auth/login")?;
        let request = self
            .apply_password(self.client.post(url))
            .await
            .json(&json!({ "username": username, "password": password }));
        let response = request
            .send()
            .await
            .map_err(|e| ApiError::network(format!("login failed: {e}")))?;
        let value = decode_json(response).await?;
        serde_json::from_value(value).map_err(|e| {
            ApiError::new(
                502,
                "invalid_response",
                "Unexpected response",
                e.to_string(),
            )
        })
    }

    pub async fn register(
        &self,
        username: &str,
        password: &str,
        display_name: Option<&str>,
        email: Option<&str>,
    ) -> Result<TokenResponse, ApiError> {
        let url = join(&self.base_url, "/api/v1/auth/register")?;
        let request = self
            .apply_password(self.client.post(url))
            .await
            .json(&json!({
                "username": username,
                "password": password,
                "display_name": display_name,
                "email": email,
            }));
        let response = request
            .send()
            .await
            .map_err(|e| ApiError::network(format!("register failed: {e}")))?;
        let value = decode_json(response).await?;
        serde_json::from_value(value).map_err(|e| {
            ApiError::new(
                502,
                "invalid_response",
                "Unexpected response",
                e.to_string(),
            )
        })
    }

    /// Revoke the presented refresh token; best effort.
    pub async fn logout(&self) -> Result<(), ApiError> {
        let refresh = self.auth.refresh_token().await?;
        let Some(refresh_token) = refresh else {
            return Ok(());
        };
        let url = join(&self.base_url, "/api/v1/auth/logout")?;
        let access = self.auth.access_token().await.ok();
        let mut request = self
            .client
            .post(url)
            .json(&json!({ "refresh_token": refresh_token }));
        if let Some(token) = access {
            request = request.bearer_auth(token);
        }
        match request.send().await {
            Ok(response) if response.status().is_success() => Ok(()),
            Ok(response) => Err(decode_error(response).await),
            Err(e) => Err(ApiError::network(format!("logout failed: {e}"))),
        }
    }
}

/// Start a manager for a profile: the refresher and the store are wired here
/// so the Tauri layer never touches tokens directly.
pub fn auth_manager(
    client: reqwest::Client,
    base_url: &str,
    profile_id: &str,
    store: Arc<dyn crate::profiles::SecretStore>,
) -> Arc<AuthManager> {
    let refresher = Arc::new(HttpRefresher::new(client, base_url));
    Arc::new(AuthManager::new(refresher, store, profile_id))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn joins_paths_and_keeps_a_base_path() {
        assert_eq!(
            join("https://host", "/api/v1/x").unwrap().as_str(),
            "https://host/api/v1/x"
        );
        assert_eq!(
            join("https://host/sonzeer/", "/api/v1/x").unwrap().as_str(),
            "https://host/sonzeer/api/v1/x"
        );
    }

    #[test]
    fn query_pairs_are_encoded() {
        let mut url = join("https://host", "/api/v1/search").unwrap();
        url.query_pairs_mut().append_pair("q", "a b&c");
        assert!(url.as_str().contains("q=a+b%26c"));
    }

    #[test]
    fn retry_after_header_is_parsed() {
        let mut headers = reqwest::header::HeaderMap::new();
        headers.insert(reqwest::header::RETRY_AFTER, "9".parse().unwrap());
        assert_eq!(retry_after(&headers), Some(9));
    }
}
