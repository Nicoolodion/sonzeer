//! Spotify Web API client with encrypted token storage and rate-limit backoff.

use chrono::{DateTime, Duration, Utc};
use reqwest::Method;
use serde_json::{json, Value};
use uuid::Uuid;

use crate::error::AppError;
use crate::state::AppState;

pub const TOKEN_URL: &str = "https://accounts.spotify.com/api/token";
pub const API_BASE: &str = "https://api.spotify.com/v1";

#[derive(Debug, Clone)]
pub struct Account {
    pub id: Uuid,
    pub spotify_user_id: String,
    pub display_name: String,
    pub email: Option<String>,
    pub access_token: String,
    pub refresh_token: String,
    pub expires_at: DateTime<Utc>,
    pub scopes: Vec<String>,
}

pub async fn load_account(state: &AppState, user_id: Uuid) -> Result<Option<Account>, AppError> {
    #[derive(sqlx::FromRow)]
    struct Row {
        id: Uuid,
        user_id: Uuid,
        spotify_user_id: String,
        display_name: String,
        email: Option<String>,
        access_token_enc: Vec<u8>,
        refresh_token_enc: Vec<u8>,
        token_expires_at: DateTime<Utc>,
        scopes: Vec<String>,
    }
    let row = sqlx::query_as::<_, Row>(
        "SELECT id, user_id, spotify_user_id, display_name, email,
                access_token_enc, refresh_token_enc, token_expires_at, scopes
         FROM spotify_accounts WHERE user_id = $1",
    )
    .bind(user_id)
    .fetch_optional(&state.db)
    .await?;
    let Some(row) = row else { return Ok(None) };
    let access = super::decrypt(&state.cfg, &row.access_token_enc)
        .map_err(|e| AppError::internal(format!("cannot decrypt Spotify access token: {e}")))?;
    let refresh = super::decrypt(&state.cfg, &row.refresh_token_enc)
        .map_err(|e| AppError::internal(format!("cannot decrypt Spotify refresh token: {e}")))?;
    Ok(Some(Account {
        id: row.id,
        spotify_user_id: row.spotify_user_id,
        display_name: row.display_name,
        email: row.email,
        access_token: String::from_utf8_lossy(&access).to_string(),
        refresh_token: String::from_utf8_lossy(&refresh).to_string(),
        expires_at: row.token_expires_at,
        scopes: row.scopes,
    }))
}

pub async fn store_tokens(
    state: &AppState,
    account_id: Uuid,
    access_token: &str,
    refresh_token: Option<&str>,
    expires_in: i64,
    scopes: &[String],
) -> Result<(), AppError> {
    let access_enc = super::encrypt(&state.cfg, access_token.as_bytes())
        .map_err(|e| AppError::internal(format!("cannot encrypt access token: {e}")))?;
    let expires_at = Utc::now() + Duration::seconds(expires_in.max(60));
    if let Some(refresh) = refresh_token {
        let refresh_enc = super::encrypt(&state.cfg, refresh.as_bytes())
            .map_err(|e| AppError::internal(format!("cannot encrypt refresh token: {e}")))?;
        sqlx::query(
            "UPDATE spotify_accounts SET access_token_enc = $2, refresh_token_enc = $3,
                    token_expires_at = $4, scopes = $5, updated_at = now()
             WHERE id = $1",
        )
        .bind(account_id)
        .bind(access_enc)
        .bind(refresh_enc)
        .bind(expires_at)
        .bind(scopes.to_vec())
        .execute(&state.db)
        .await?;
    } else {
        sqlx::query(
            "UPDATE spotify_accounts SET access_token_enc = $2, token_expires_at = $3,
                    scopes = $4, updated_at = now()
             WHERE id = $1",
        )
        .bind(account_id)
        .bind(access_enc)
        .bind(expires_at)
        .bind(scopes.to_vec())
        .execute(&state.db)
        .await?;
    }
    Ok(())
}

pub async fn refresh_account(state: &AppState, account: &mut Account) -> Result<(), AppError> {
    let resp = state
        .http
        .post(TOKEN_URL)
        .form(&[
            ("grant_type", "refresh_token"),
            ("refresh_token", account.refresh_token.as_str()),
            ("client_id", state.cfg.spotify_client_id.as_str()),
            ("client_secret", state.cfg.spotify_client_secret.as_str()),
        ])
        .send()
        .await
        .map_err(|e| AppError::internal(format!("Spotify token refresh failed: {e}")))?;
    let status = resp.status();
    let value: Value = resp.json().await.unwrap_or(Value::Null);
    if !status.is_success() {
        return Err(AppError::new(
            axum::http::StatusCode::BAD_GATEWAY,
            "spotify_sync_failed",
            "Spotify token refresh failed",
            value
                .get("error_description")
                .and_then(|v| v.as_str())
                .unwrap_or("Spotify rejected the refresh token")
                .to_string(),
        ));
    }
    let access = value
        .get("access_token")
        .and_then(|v| v.as_str())
        .ok_or_else(|| AppError::internal("Spotify refresh response has no access_token"))?;
    let expires_in = value
        .get("expires_in")
        .and_then(|v| v.as_i64())
        .unwrap_or(3600);
    let refresh = value.get("refresh_token").and_then(|v| v.as_str());
    let scopes: Vec<String> = value
        .get("scope")
        .and_then(|v| v.as_str())
        .map(|s| s.split_whitespace().map(str::to_string).collect())
        .unwrap_or_else(|| account.scopes.clone());
    store_tokens(
        state,
        account.id,
        access,
        refresh.or(Some(account.refresh_token.as_str())),
        expires_in,
        &scopes,
    )
    .await?;
    account.access_token = access.to_string();
    if let Some(refresh) = refresh {
        account.refresh_token = refresh.to_string();
    }
    account.expires_at = Utc::now() + Duration::seconds(expires_in.max(60));
    account.scopes = scopes;
    Ok(())
}

pub async fn access_token(state: &AppState, account: &mut Account) -> Result<String, AppError> {
    if account.expires_at <= Utc::now() + Duration::seconds(60) {
        refresh_account(state, account).await?;
    }
    Ok(account.access_token.clone())
}

/// Issue an API request with up to three attempts on HTTP 429, honouring
/// `Retry-After`.
pub async fn request(
    state: &AppState,
    token: &str,
    method: Method,
    url: &str,
    body: Option<Value>,
) -> Result<(reqwest::StatusCode, Value), AppError> {
    let mut last_status = reqwest::StatusCode::INTERNAL_SERVER_ERROR;
    for attempt in 0..3u64 {
        let mut req = state
            .http
            .request(method.clone(), url)
            .bearer_auth(token)
            .timeout(std::time::Duration::from_secs(30));
        if let Some(body) = &body {
            req = req.json(body);
        }
        let resp = req
            .send()
            .await
            .map_err(|e| AppError::internal(format!("Spotify request failed: {e}")))?;
        last_status = resp.status();
        if last_status.as_u16() == 429 {
            let retry_after = resp
                .headers()
                .get(reqwest::header::RETRY_AFTER)
                .and_then(|v| v.to_str().ok())
                .and_then(|v| v.parse::<u64>().ok())
                .unwrap_or(2 * (attempt + 1));
            tokio::time::sleep(std::time::Duration::from_secs(retry_after.min(30))).await;
            continue;
        }
        let text = resp.text().await.unwrap_or_default();
        if !last_status.is_success() {
            tracing::warn!(
                status = %last_status,
                body = %text.chars().take(500).collect::<String>(),
                "Spotify API request failed"
            );
        }
        let value = if text.trim().is_empty() {
            Value::Null
        } else {
            serde_json::from_str(&text).unwrap_or(Value::String(text))
        };
        if last_status.is_success() {
            return Ok((last_status, value));
        }
        let message = value
            .get("error")
            .and_then(|e| e.get("message"))
            .and_then(|m| m.as_str());
        let detail = match (last_status.as_u16(), message) {
            (403, Some(message)) => format!(
                "Spotify refused the request: {message}. If the Spotify app is in Development Mode, add this Spotify account under Users and Access in the Spotify Developer Dashboard."
            ),
            (403, None) => "Spotify refused the request (HTTP 403). If the Spotify app is in Development Mode, add this Spotify account under Users and Access in the Spotify Developer Dashboard.".to_string(),
            (_, Some(message)) => message.to_string(),
            _ => format!("Spotify HTTP {last_status}"),
        };
        return Err(AppError::new(
            axum::http::StatusCode::BAD_GATEWAY,
            "spotify_sync_failed",
            "Spotify request failed",
            detail,
        ));
    }
    Err(AppError::new(
        axum::http::StatusCode::BAD_GATEWAY,
        "spotify_sync_failed",
        "Spotify rate limited",
        format!("Gave up after retries (last status {last_status})"),
    ))
}

pub async fn get_json(state: &AppState, token: &str, url: &str) -> Result<Value, AppError> {
    Ok(request(state, token, Method::GET, url, None).await?.1)
}

pub async fn ensure_session(
    state: &AppState,
    user_id: Uuid,
) -> Result<(Account, String), AppError> {
    let mut account = load_account(state, user_id).await?.ok_or_else(|| {
        AppError::new(
            axum::http::StatusCode::CONFLICT,
            "spotify_not_connected",
            "Spotify is not connected",
            "Link a Spotify account first.",
        )
    })?;
    let token = access_token(state, &mut account).await?;
    Ok((account, token))
}

/// Refresh every account expiring within five minutes.
pub async fn refresh_expiring(state: &AppState) -> Result<Value, AppError> {
    let ids: Vec<Uuid> = sqlx::query_scalar(
        "SELECT id FROM spotify_accounts WHERE token_expires_at < now() + interval '5 minutes'",
    )
    .fetch_all(&state.db)
    .await?;
    let mut refreshed = 0;
    for id in &ids {
        #[derive(sqlx::FromRow)]
        struct Row {
            user_id: Uuid,
        }
        if let Some(row) =
            sqlx::query_as::<_, Row>("SELECT user_id FROM spotify_accounts WHERE id = $1")
                .bind(id)
                .fetch_optional(&state.db)
                .await?
        {
            if let Ok(Some(mut account)) = load_account(state, row.user_id).await {
                if refresh_account(state, &mut account).await.is_ok() {
                    refreshed += 1;
                }
            }
        }
    }
    Ok(json!({"status": "ok", "refreshed": refreshed, "checked": ids.len()}))
}

/// Helper used by OAuth to look up the user's own profile.
pub async fn me(state: &AppState, token: &str) -> Result<Value, AppError> {
    get_json(state, token, &format!("{API_BASE}/me")).await
}
