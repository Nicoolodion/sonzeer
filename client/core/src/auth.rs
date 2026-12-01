//! Token lifecycle: in-memory access tokens with a strictly single-flight
//! refresh.
//!
//! The server rotates refresh tokens and revokes the whole family when an
//! already-rotated token is reused. Two concurrent refreshes would therefore
//! log the user out, so every refresh path funnels through one mutex and
//! callers that lost the race reuse the token the winner produced.

use std::sync::Arc;

use async_trait::async_trait;
use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use tokio::sync::Mutex;

use crate::error::ApiError;
use crate::profiles::{secret_key, SecretStore, StoreError, SECRET_REFRESH_TOKEN};

/// User document returned by the server on login/refresh.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AuthUser {
    pub id: String,
    pub username: String,
    pub display_name: String,
    #[serde(default)]
    pub email: Option<String>,
    pub role: String,
    #[serde(default)]
    pub is_active: bool,
    #[serde(default)]
    pub created_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TokenResponse {
    pub access_token: String,
    pub refresh_token: String,
    #[serde(default)]
    pub token_type: String,
    #[serde(default)]
    pub expires_in: i64,
    #[serde(default)]
    pub user: Option<AuthUser>,
}

/// Performs the network refresh. Kept behind a trait so the manager can be
/// tested without a server and so HTTP stays in the API layer.
#[async_trait]
pub trait TokenRefresher: Send + Sync {
    async fn refresh(&self, refresh_token: &str) -> Result<TokenResponse, ApiError>;
}

#[derive(Debug, Clone)]
struct AccessToken {
    value: String,
    expires_at: DateTime<Utc>,
}

#[derive(Default)]
struct Inner {
    access: Option<AccessToken>,
    refresh: Option<String>,
    user: Option<AuthUser>,
}

pub struct AuthManager {
    refresher: Arc<dyn TokenRefresher>,
    store: Arc<dyn SecretStore>,
    profile_id: String,
    inner: Mutex<Inner>,
    /// Serializes refreshes. Held across the network call on purpose.
    refresh_lock: Mutex<()>,
    /// Refresh slightly before expiry so a request does not race the clock.
    skew: Duration,
}

impl AuthManager {
    pub fn new(
        refresher: Arc<dyn TokenRefresher>,
        store: Arc<dyn SecretStore>,
        profile_id: impl Into<String>,
    ) -> Self {
        Self {
            refresher,
            store,
            profile_id: profile_id.into(),
            inner: Mutex::new(Inner::default()),
            refresh_lock: Mutex::new(()),
            skew: Duration::seconds(30),
        }
    }

    pub fn profile_id(&self) -> &str {
        &self.profile_id
    }

    fn refresh_key(&self) -> String {
        secret_key(&self.profile_id, SECRET_REFRESH_TOKEN)
    }

    /// Install a fresh session (after login/register/refresh).
    pub async fn set_session(&self, tokens: TokenResponse) -> Result<(), ApiError> {
        self.persist_refresh(&tokens.refresh_token).await?;
        let mut inner = self.inner.lock().await;
        inner.apply(tokens, self.skew);
        Ok(())
    }

    /// Restore the session from the secure store, refreshing immediately.
    /// Errors with `not_authenticated` when no refresh token is stored or the
    /// server rejects it.
    pub async fn bootstrap(&self) -> Result<AuthUser, ApiError> {
        let has_refresh = self
            .store
            .get(&self.refresh_key())
            .await
            .map_err(map_store)?
            .is_some();
        if !has_refresh {
            return Err(ApiError::not_authenticated("No stored session"));
        }
        let _guard = self.refresh_lock.lock().await;
        self.refresh_locked().await?;
        let inner = self.inner.lock().await;
        inner
            .user
            .clone()
            .ok_or_else(|| ApiError::not_authenticated("Session user is unknown"))
    }

    /// Current access token, refreshing when missing or close to expiry.
    pub async fn access_token(&self) -> Result<String, ApiError> {
        {
            let inner = self.inner.lock().await;
            if let Some(token) = inner.access.as_ref() {
                if token.expires_at > Utc::now() {
                    return Ok(token.value.clone());
                }
            }
        }
        let _guard = self.refresh_lock.lock().await;
        {
            let inner = self.inner.lock().await;
            if let Some(token) = inner.access.as_ref() {
                if token.expires_at > Utc::now() {
                    return Ok(token.value.clone());
                }
            }
        }
        self.refresh_locked().await?;
        let inner = self.inner.lock().await;
        Ok(inner
            .access
            .as_ref()
            .map(|t| t.value.clone())
            .unwrap_or_default())
    }

    /// Called after a 401: if another task already replaced `used`, reuse its
    /// token; otherwise refresh exactly once.
    pub async fn refresh_after_unauthorized(&self, used: &str) -> Result<String, ApiError> {
        let _guard = self.refresh_lock.lock().await;
        {
            let inner = self.inner.lock().await;
            if let Some(token) = inner.access.as_ref() {
                if token.value != used && token.expires_at > Utc::now() {
                    return Ok(token.value.clone());
                }
            }
        }
        self.refresh_locked().await?;
        let inner = self.inner.lock().await;
        Ok(inner
            .access
            .as_ref()
            .map(|t| t.value.clone())
            .unwrap_or_default())
    }

    pub async fn user(&self) -> Option<AuthUser> {
        self.inner.lock().await.user.clone()
    }

    pub async fn has_session(&self) -> bool {
        self.inner.lock().await.access.is_some()
    }

    /// Drop in-memory tokens but keep the stored refresh token (session
    /// expired: the UI routes to login and the profile is preserved).
    pub async fn clear_memory(&self) {
        let mut inner = self.inner.lock().await;
        inner.access = None;
    }

    /// Forget the session completely, including the stored refresh token.
    pub async fn clear_all(&self) -> Result<(), ApiError> {
        {
            let mut inner = self.inner.lock().await;
            inner.access = None;
            inner.refresh = None;
            inner.user = None;
        }
        self.store
            .delete(&self.refresh_key())
            .await
            .map_err(map_store)
    }

    /// The stored refresh token, used for an explicit logout call.
    pub async fn refresh_token(&self) -> Result<Option<String>, ApiError> {
        if let Some(token) = self.inner.lock().await.refresh.clone() {
            return Ok(Some(token));
        }
        self.store.get(&self.refresh_key()).await.map_err(map_store)
    }

    // Must be called with `refresh_lock` held.
    async fn refresh_locked(&self) -> Result<(), ApiError> {
        let refresh_token = {
            if let Some(token) = self.inner.lock().await.refresh.clone() {
                Some(token)
            } else {
                self.store
                    .get(&self.refresh_key())
                    .await
                    .map_err(map_store)?
            }
        };
        let Some(refresh_token) = refresh_token else {
            return Err(ApiError::not_authenticated("No refresh token"));
        };

        match self.refresher.refresh(&refresh_token).await {
            Ok(tokens) => {
                self.persist_refresh(&tokens.refresh_token).await?;
                let mut inner = self.inner.lock().await;
                inner.apply(tokens, self.skew);
                Ok(())
            }
            Err(error) if error.is_unauthorized() => {
                // The family was revoked or the token expired. Keeping it
                // would only cause another reuse detection later.
                self.inner.lock().await.access = None;
                self.inner.lock().await.refresh = None;
                let _ = self.store.delete(&self.refresh_key()).await;
                Err(error)
            }
            Err(error) => Err(error),
        }
    }

    async fn persist_refresh(&self, token: &str) -> Result<(), ApiError> {
        self.store
            .set(&self.refresh_key(), token)
            .await
            .map_err(map_store)
    }
}

impl Inner {
    fn apply(&mut self, tokens: TokenResponse, skew: Duration) {
        let ttl = tokens.expires_in.max(0);
        self.access = Some(AccessToken {
            value: tokens.access_token,
            expires_at: Utc::now() + Duration::seconds(ttl) - skew,
        });
        self.refresh = Some(tokens.refresh_token);
        if tokens.user.is_some() {
            self.user = tokens.user;
        }
    }
}

fn map_store(error: StoreError) -> ApiError {
    ApiError::new(
        0,
        "secure_store_error",
        "Secure storage unavailable",
        error.message,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::profiles::MemorySecretStore;
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct CountingRefresher {
        calls: AtomicUsize,
        delay_ms: u64,
    }

    #[async_trait]
    impl TokenRefresher for CountingRefresher {
        async fn refresh(&self, refresh_token: &str) -> Result<TokenResponse, ApiError> {
            let n = self.calls.fetch_add(1, Ordering::SeqCst) + 1;
            if self.delay_ms > 0 {
                tokio::time::sleep(std::time::Duration::from_millis(self.delay_ms)).await;
            }
            if refresh_token == "revoked" {
                return Err(ApiError::new(
                    401,
                    "invalid_credentials",
                    "Unauthorized",
                    "revoked",
                ));
            }
            Ok(TokenResponse {
                access_token: format!("access-{n}"),
                refresh_token: format!("refresh-{n}"),
                token_type: "Bearer".to_string(),
                expires_in: 900,
                user: Some(AuthUser {
                    id: "u1".to_string(),
                    username: "ada".to_string(),
                    display_name: "Ada".to_string(),
                    email: None,
                    role: "user".to_string(),
                    is_active: true,
                    created_at: None,
                }),
            })
        }
    }

    fn manager(
        calls: Arc<AtomicUsize>,
        delay_ms: u64,
        store: Arc<MemorySecretStore>,
    ) -> AuthManager {
        // The refresher owns the counter; wrap it with a shim that reports.
        let refresher = Arc::new(ReportingRefresher {
            calls,
            inner: CountingRefresher {
                calls: AtomicUsize::new(0),
                delay_ms,
            },
        });
        AuthManager::new(refresher, store, "p1")
    }

    struct ReportingRefresher {
        calls: Arc<AtomicUsize>,
        inner: CountingRefresher,
    }

    #[async_trait]
    impl TokenRefresher for ReportingRefresher {
        async fn refresh(&self, refresh_token: &str) -> Result<TokenResponse, ApiError> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            self.inner.refresh(refresh_token).await
        }
    }

    #[tokio::test]
    async fn concurrent_refreshes_are_single_flight() {
        let calls = Arc::new(AtomicUsize::new(0));
        let store = Arc::new(MemorySecretStore::new());
        let auth = Arc::new(manager(calls.clone(), 40, store.clone()));
        auth.set_session(TokenResponse {
            access_token: "stale".into(),
            refresh_token: "seed".into(),
            token_type: "Bearer".into(),
            expires_in: 900,
            user: None,
        })
        .await
        .unwrap();
        auth.clear_memory().await;

        let mut handles = Vec::new();
        for _ in 0..8 {
            let auth = auth.clone();
            handles.push(tokio::spawn(
                async move { auth.access_token().await.unwrap() },
            ));
        }
        let mut tokens = Vec::new();
        for handle in handles {
            tokens.push(handle.await.unwrap());
        }
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert!(tokens.iter().all(|t| t == "access-1"));
    }

    #[tokio::test]
    async fn rotated_refresh_token_is_persisted() {
        let calls = Arc::new(AtomicUsize::new(0));
        let store = Arc::new(MemorySecretStore::new());
        let auth = manager(calls, 0, store.clone());
        auth.set_session(TokenResponse {
            access_token: "stale".into(),
            refresh_token: "seed".into(),
            token_type: "Bearer".into(),
            expires_in: 900,
            user: None,
        })
        .await
        .unwrap();
        auth.clear_memory().await;
        auth.access_token().await.unwrap();
        let key = secret_key("p1", SECRET_REFRESH_TOKEN);
        assert_eq!(store.get(&key).await.unwrap().as_deref(), Some("refresh-1"));
    }

    #[tokio::test]
    async fn unauthorized_refresh_drops_the_session() {
        let calls = Arc::new(AtomicUsize::new(0));
        let store = Arc::new(MemorySecretStore::new());
        store
            .set(&secret_key("p1", SECRET_REFRESH_TOKEN), "revoked")
            .await
            .unwrap();
        let auth = manager(calls, 0, store.clone());
        let error = auth.access_token().await.unwrap_err();
        assert_eq!(error.code, "invalid_credentials");
        assert!(store
            .get(&secret_key("p1", SECRET_REFRESH_TOKEN))
            .await
            .unwrap()
            .is_none());
        assert!(!auth.has_session().await);
    }

    #[tokio::test]
    async fn bootstrap_without_refresh_token_is_not_authenticated() {
        let store = Arc::new(MemorySecretStore::new());
        let auth = manager(Arc::new(AtomicUsize::new(0)), 0, store);
        let error = auth.bootstrap().await.unwrap_err();
        assert_eq!(error.code, "not_authenticated");
    }

    #[tokio::test]
    async fn fresh_access_token_is_reused() {
        let calls = Arc::new(AtomicUsize::new(0));
        let store = Arc::new(MemorySecretStore::new());
        let auth = manager(calls.clone(), 0, store);
        auth.set_session(TokenResponse {
            access_token: "access-1".into(),
            refresh_token: "refresh-1".into(),
            token_type: "Bearer".into(),
            expires_in: 900,
            user: None,
        })
        .await
        .unwrap();
        assert_eq!(auth.access_token().await.unwrap(), "access-1");
        assert_eq!(auth.access_token().await.unwrap(), "access-1");
        assert_eq!(calls.load(Ordering::SeqCst), 0);
    }
}
