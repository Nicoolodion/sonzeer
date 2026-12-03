//! Request extractors: bearer authentication, admin guard and the instance
//! password gate.

use axum::extract::FromRequestParts;
use axum::http::request::Parts;
use axum::http::HeaderMap;
use uuid::Uuid;

use crate::auth::password::verify_instance_password;
use crate::auth::tokens::verify_access_token;
use crate::error::AppError;
use crate::state::AppState;

pub const SERVER_PASSWORD_HEADER: &str = "x-sonzeer-server-password";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    User,
    Admin,
}

impl Role {
    pub fn parse(value: &str) -> Self {
        if value == "admin" {
            Role::Admin
        } else {
            Role::User
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Role::User => "user",
            Role::Admin => "admin",
        }
    }
}

#[derive(Debug, Clone)]
pub struct AuthUser {
    pub id: Uuid,
    pub username: String,
    pub display_name: String,
    pub role: Role,
    pub token_version: i32,
}

impl AuthUser {
    pub fn is_admin(&self) -> bool {
        self.role == Role::Admin
    }
}

pub fn bearer_token(headers: &HeaderMap) -> Option<&str> {
    headers
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| {
            let v = v.trim();
            v.strip_prefix("Bearer ")
                .or_else(|| v.strip_prefix("bearer "))
                .map(str::trim)
        })
        .filter(|v| !v.is_empty())
}

#[derive(sqlx::FromRow)]
struct UserRow {
    id: Uuid,
    username: String,
    display_name: String,
    role: String,
    is_active: bool,
    token_version: i32,
    deleted_at: Option<chrono::DateTime<chrono::Utc>>,
}

pub async fn load_user(state: &AppState, user_id: Uuid) -> Result<AuthUser, AppError> {
    let row = sqlx::query_as::<_, UserRow>(
        "SELECT id, username, display_name, role, is_active, token_version, deleted_at
         FROM users WHERE id = $1",
    )
    .bind(user_id)
    .fetch_optional(&state.db)
    .await?
    .ok_or_else(|| AppError::unauthorized("invalid_credentials", "Session is no longer valid"))?;

    if !row.is_active || row.deleted_at.is_some() {
        return Err(AppError::forbidden(
            "account_disabled",
            "This account has been disabled",
        ));
    }

    Ok(AuthUser {
        id: row.id,
        username: row.username,
        display_name: row.display_name,
        role: Role::parse(&row.role),
        token_version: row.token_version,
    })
}

impl FromRequestParts<AppState> for AuthUser {
    type Rejection = AppError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        let token = bearer_token(&parts.headers)
            .ok_or_else(|| AppError::unauthorized("invalid_credentials", "Missing bearer token"))?;
        let claims = verify_access_token(&state.cfg, token).map_err(|_| {
            AppError::unauthorized("invalid_credentials", "Access token is invalid or expired")
        })?;
        let user = load_user(state, claims.sub).await?;
        if user.token_version != claims.token_version {
            return Err(AppError::unauthorized(
                "invalid_credentials",
                "Access token has been revoked",
            ));
        }
        // Audio range requests are the playback hot path: a single track can
        // legitimately issue dozens per minute (read-ahead, seeks, skips), and
        // multiple concurrent streams share one user id. Applying the generic
        // API budget here used to return 429 mid-playback. The signed-token
        // `/audio/{id}/stream` route already bypasses this extractor, so keep
        // both streaming paths consistent and leave the limit for real API
        // calls, auth and mutations.
        if !is_streaming_path(parts.uri.path()) {
            let key = format!("api:user:{}", user.id);
            if !state
                .limiter
                .check(&key, 120, std::time::Duration::from_secs(60))
                .await
            {
                return Err(AppError::RateLimited {
                    retry_after_secs: 60,
                });
            }
        }
        if !user.is_admin()
            && crate::admin::settings::get_bool(
                &state.db,
                crate::admin::settings::MAINTENANCE_MODE,
                false,
            )
            .await
        {
            return Err(AppError::new(
                axum::http::StatusCode::SERVICE_UNAVAILABLE,
                "maintenance_mode",
                "Maintenance in progress",
                "The server is in maintenance mode; try again later.",
            ));
        }
        Ok(user)
    }
}

pub struct AdminUser(pub AuthUser);

impl FromRequestParts<AppState> for AdminUser {
    type Rejection = AppError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        let user = AuthUser::from_request_parts(parts, state).await?;
        if !user.is_admin() {
            return Err(AppError::forbidden(
                "forbidden",
                "Administrator access is required",
            ));
        }
        Ok(AdminUser(user))
    }
}

/// Derive a user from a signed stream token (used by `<audio>` tags that
/// cannot set an Authorization header).
pub async fn user_from_stream_token(
    state: &AppState,
    token: &str,
) -> Result<(Uuid, AuthUser), AppError> {
    let (audio_id, user_id) = crate::auth::tokens::verify_stream_token(&state.cfg, token)
        .map_err(|_| AppError::unauthorized("invalid_credentials", "Invalid stream token"))?;
    let user = load_user(state, user_id).await?;
    Ok((audio_id, user))
}

pub fn require_instance_password(state: &AppState, headers: &HeaderMap) -> Result<(), AppError> {
    if !state.cfg.instance_gate_enabled() {
        return Ok(());
    }
    let provided = headers
        .get(SERVER_PASSWORD_HEADER)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    let ok = verify_instance_password(
        state.cfg.server_password.as_deref(),
        state.cfg.server_password_hash.as_deref(),
        provided,
    );
    if ok {
        Ok(())
    } else {
        Err(AppError::unauthorized(
            "server_password_required",
            "The server password is missing or incorrect",
        ))
    }
}

/// Rate limit helper for auth endpoints. Keys combine IP and username to
/// stop both spray and targeted guessing.
pub async fn rate_limit_auth(
    state: &AppState,
    headers: &HeaderMap,
    username: Option<&str>,
) -> Result<(), AppError> {
    let ip = crate::rate_limit::client_ip(headers, state.cfg.trust_proxy);
    let ip_key = format!("auth:ip:{ip}");
    if !state
        .limiter
        .check(&ip_key, 10, std::time::Duration::from_secs(60))
        .await
    {
        let retry = state
            .limiter
            .retry_after(&ip_key, std::time::Duration::from_secs(60))
            .await;
        return Err(AppError::RateLimited {
            retry_after_secs: retry,
        });
    }
    if let Some(name) = username {
        let user_key = format!("auth:user:{}", name.to_lowercase());
        if !state
            .limiter
            .check(&user_key, 5, std::time::Duration::from_secs(60))
            .await
        {
            return Err(AppError::RateLimited {
                retry_after_secs: 60,
            });
        }
    }
    Ok(())
}

/// Range streaming is intentionally exempt from the generic per-user API
/// budget; the server still authenticates and authorises every request.
fn is_streaming_path(path: &str) -> bool {
    path.ends_with("/stream")
}

#[cfg(test)]
mod tests {
    use super::is_streaming_path;

    #[test]
    fn streaming_paths_are_exempt_from_the_api_budget() {
        assert!(is_streaming_path("/api/v1/tracks/abc/stream"));
        assert!(is_streaming_path("/api/v1/audio/abc/stream"));
        assert!(is_streaming_path("/api/v1/previews/abc/stream"));
        assert!(!is_streaming_path("/api/v1/tracks/abc"));
        assert!(!is_streaming_path("/api/v1/tracks/abc/stream-token"));
        assert!(!is_streaming_path("/api/v1/admin/users"));
    }
}
