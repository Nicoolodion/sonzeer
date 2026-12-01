//! Connect, register, login, refresh, logout, profile and session routes.

use axum::extract::State;
use axum::http::HeaderMap;
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use uuid::Uuid;

use crate::admin::settings;
use crate::audit;
use crate::auth::extractors::{rate_limit_auth, require_instance_password, AuthUser};
use crate::auth::password::{hash_password, verify_password};
use crate::auth::tokens::{
    hash_refresh_token, issue_access_token, new_refresh_token, refresh_expiry, verify_access_token,
};
use crate::error::{ApiResult, AppError};
use crate::state::AppState;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Serialize)]
pub struct ConnectResponse {
    pub server_name: String,
    pub version: String,
    pub registration_enabled: bool,
    pub spotify_enabled: bool,
    pub password_ok: bool,
}

pub async fn connect(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> ApiResult<Json<ConnectResponse>> {
    rate_limit_auth(&state, &headers, None).await?;
    let gate = require_instance_password(&state, &headers);
    let registration_enabled =
        settings::registration_enabled(&state.db, state.cfg.registration_enabled).await;
    Ok(Json(ConnectResponse {
        server_name: state.cfg.server_name.clone(),
        version: VERSION.to_string(),
        registration_enabled,
        spotify_enabled: state.cfg.spotify_enabled(),
        password_ok: gate.is_ok(),
    }))
}

#[derive(Debug, Deserialize)]
pub struct RegisterRequest {
    pub username: String,
    pub password: String,
    #[serde(default)]
    pub display_name: Option<String>,
    #[serde(default)]
    pub email: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct LoginRequest {
    pub username: String,
    pub password: String,
}

#[derive(Debug, Deserialize)]
pub struct RefreshRequest {
    pub refresh_token: String,
}

#[derive(Debug, Deserialize)]
pub struct LogoutRequest {
    #[serde(default)]
    pub refresh_token: Option<String>,
    #[serde(default)]
    pub all_sessions: bool,
}

#[derive(Debug, Deserialize)]
pub struct UpdateProfileRequest {
    #[serde(default)]
    pub display_name: Option<String>,
    #[serde(default)]
    pub email: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct ChangePasswordRequest {
    pub current_password: String,
    pub new_password: String,
}

#[derive(Debug, Serialize)]
pub struct UserDto {
    pub id: Uuid,
    pub username: String,
    pub display_name: String,
    pub email: Option<String>,
    pub role: String,
    pub is_active: bool,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Serialize)]
pub struct TokenResponse {
    pub access_token: String,
    pub refresh_token: String,
    pub token_type: &'static str,
    pub expires_in: i64,
    pub user: UserDto,
}

#[derive(sqlx::FromRow)]
struct UserRecord {
    id: Uuid,
    username: String,
    display_name: String,
    email: Option<String>,
    password_hash: String,
    role: String,
    is_active: bool,
    token_version: i32,
    created_at: DateTime<Utc>,
    deleted_at: Option<DateTime<Utc>>,
}

impl UserRecord {
    fn dto(&self) -> UserDto {
        UserDto {
            id: self.id,
            username: self.username.clone(),
            display_name: self.display_name.clone(),
            email: self.email.clone(),
            role: self.role.clone(),
            is_active: self.is_active,
            created_at: self.created_at,
        }
    }
}

async fn fetch_user(db: &PgPool, username: &str) -> Result<Option<UserRecord>, AppError> {
    Ok(sqlx::query_as::<_, UserRecord>(
        "SELECT id, username, display_name, email, password_hash, role, is_active,
                token_version, created_at, deleted_at
         FROM users WHERE username = $1::text::citext",
    )
    .bind(username)
    .fetch_optional(db)
    .await?)
}

async fn fetch_user_by_id(db: &PgPool, id: Uuid) -> Result<Option<UserRecord>, AppError> {
    Ok(sqlx::query_as::<_, UserRecord>(
        "SELECT id, username, display_name, email, password_hash, role, is_active,
                token_version, created_at, deleted_at
         FROM users WHERE id = $1",
    )
    .bind(id)
    .fetch_optional(db)
    .await?)
}

fn validate_username(name: &str) -> Result<(), AppError> {
    if !(3..=32).contains(&name.len()) {
        return Err(AppError::validation(
            "username must be between 3 and 32 characters",
        ));
    }
    if !name
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-' || c == '.')
    {
        return Err(AppError::validation(
            "username may only contain letters, digits, '.', '-' and '_'",
        ));
    }
    Ok(())
}

fn validate_password(pw: &str) -> Result<(), AppError> {
    if !(8..=128).contains(&pw.len()) {
        return Err(AppError::validation(
            "password must be between 8 and 128 characters",
        ));
    }
    Ok(())
}

async fn issue_session(
    state: &AppState,
    user: &UserRecord,
    headers: &HeaderMap,
    family_id: Uuid,
    parent_id: Option<Uuid>,
) -> Result<TokenResponse, AppError> {
    let refresh_token = new_refresh_token();
    let token_hash = hash_refresh_token(&refresh_token);
    let ua = headers
        .get(axum::http::header::USER_AGENT)
        .and_then(|v| v.to_str().ok())
        .map(|v| v.chars().take(300).collect::<String>());
    let ip = crate::rate_limit::client_ip(headers, state.cfg.trust_proxy);
    let ip = ip.parse::<std::net::IpAddr>().ok().map(|_| ip);

    sqlx::query(
        "INSERT INTO refresh_tokens
            (id, user_id, token_hash, family_id, parent_id, user_agent, ip, expires_at)
         VALUES ($1, $2, $3, $4, $5, $6, $7::text::inet, $8)",
    )
    .bind(Uuid::now_v7())
    .bind(user.id)
    .bind(&token_hash)
    .bind(family_id)
    .bind(parent_id)
    .bind(ua)
    .bind(ip)
    .bind(refresh_expiry(&state.cfg))
    .execute(&state.db)
    .await?;

    let access = issue_access_token(&state.cfg, user.id, &user.role, user.token_version)?;
    Ok(TokenResponse {
        access_token: access.token,
        refresh_token,
        token_type: "Bearer",
        expires_in: access.expires_in,
        user: user.dto(),
    })
}

pub async fn register(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<RegisterRequest>,
) -> ApiResult<Json<TokenResponse>> {
    require_instance_password(&state, &headers)?;
    rate_limit_auth(&state, &headers, Some(&body.username)).await?;
    if !settings::registration_enabled(&state.db, state.cfg.registration_enabled).await {
        return Err(AppError::forbidden(
            "registration_disabled",
            "Registration is disabled on this server",
        ));
    }
    validate_username(&body.username)?;
    validate_password(&body.password)?;

    let max_users = settings::get_i64(&state.db, settings::MAX_USERS, 0).await;
    if max_users > 0 {
        let count: i64 = sqlx::query_scalar("SELECT count(*) FROM users WHERE deleted_at IS NULL")
            .fetch_one(&state.db)
            .await?;
        if count >= max_users {
            return Err(AppError::quota("The server has reached its user limit"));
        }
    }

    let hash = hash_password(&body.password)
        .map_err(|e| AppError::internal(format!("password hashing failed: {e}")))?;
    let id = Uuid::now_v7();
    let display_name = body
        .display_name
        .filter(|v| !v.trim().is_empty())
        .unwrap_or_else(|| body.username.clone());
    let email = body.email.filter(|v| !v.trim().is_empty());

    sqlx::query(
        "INSERT INTO users (id, username, display_name, email, password_hash, role)
         VALUES ($1, $2::text::citext, $3, $4::text::citext, $5, 'user')",
    )
    .bind(id)
    .bind(&body.username)
    .bind(&display_name)
    .bind(&email)
    .bind(&hash)
    .execute(&state.db)
    .await
    .map_err(|e| match e {
        sqlx::Error::Database(db) if db.is_unique_violation() => {
            AppError::conflict("conflict", "That username or email is already taken")
        }
        other => other.into(),
    })?;

    let user = fetch_user_by_id(&state.db, id)
        .await?
        .ok_or_else(|| AppError::internal("user disappeared after insert"))?;
    audit::record(
        &state.db,
        Some(user.id),
        "auth.register",
        Some("user"),
        Some(&user.id.to_string()),
        None,
        serde_json::json!({"username": user.username}),
    )
    .await;
    let token = issue_session(&state, &user, &headers, Uuid::now_v7(), None).await?;
    Ok(Json(token))
}

pub async fn login(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<LoginRequest>,
) -> ApiResult<Json<TokenResponse>> {
    require_instance_password(&state, &headers)?;
    rate_limit_auth(&state, &headers, Some(&body.username)).await?;

    let user = fetch_user(&state.db, &body.username).await?;
    let Some(user) = user else {
        audit::record(
            &state.db,
            None,
            "auth.login_failed",
            Some("user"),
            Some(&body.username),
            None,
            serde_json::json!({"reason": "unknown_user"}),
        )
        .await;
        return Err(AppError::unauthorized(
            "invalid_credentials",
            "Invalid username or password",
        ));
    };

    if user.deleted_at.is_some() || !user.is_active {
        return Err(AppError::forbidden(
            "account_disabled",
            "This account has been disabled",
        ));
    }
    if !verify_password(&user.password_hash, &body.password) {
        audit::record(
            &state.db,
            Some(user.id),
            "auth.login_failed",
            Some("user"),
            Some(&user.id.to_string()),
            None,
            serde_json::json!({"reason": "bad_password"}),
        )
        .await;
        return Err(AppError::unauthorized(
            "invalid_credentials",
            "Invalid username or password",
        ));
    }

    sqlx::query("UPDATE users SET last_login_at = now() WHERE id = $1")
        .bind(user.id)
        .execute(&state.db)
        .await?;
    audit::record(
        &state.db,
        Some(user.id),
        "auth.login",
        Some("user"),
        Some(&user.id.to_string()),
        None,
        serde_json::json!({}),
    )
    .await;

    let token = issue_session(&state, &user, &headers, Uuid::now_v7(), None).await?;
    Ok(Json(token))
}

#[derive(sqlx::FromRow)]
struct RefreshRow {
    id: Uuid,
    user_id: Uuid,
    family_id: Uuid,
    expires_at: DateTime<Utc>,
    revoked_at: Option<DateTime<Utc>>,
}

pub async fn refresh(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<RefreshRequest>,
) -> ApiResult<Json<TokenResponse>> {
    rate_limit_auth(&state, &headers, None).await?;
    let hash = hash_refresh_token(&body.refresh_token);

    let mut tx = state.db.begin().await?;
    let row = sqlx::query_as::<_, RefreshRow>(
        "SELECT id, user_id, family_id, expires_at, revoked_at
         FROM refresh_tokens WHERE token_hash = $1 FOR UPDATE",
    )
    .bind(&hash)
    .fetch_optional(&mut *tx)
    .await?;

    let Some(row) = row else {
        return Err(AppError::unauthorized(
            "invalid_credentials",
            "Refresh token is invalid",
        ));
    };

    if row.revoked_at.is_some() {
        // Reuse of a rotated token: burn the whole family.
        sqlx::query(
            "UPDATE refresh_tokens SET revoked_at = now()
             WHERE family_id = $1 AND revoked_at IS NULL",
        )
        .bind(row.family_id)
        .execute(&mut *tx)
        .await?;
        // Access tokens are stateless; bump the version so the stolen access
        // token dies immediately too, not after its 15-minute TTL.
        sqlx::query("UPDATE users SET token_version = token_version + 1 WHERE id = $1")
            .bind(row.user_id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        audit::record(
            &state.db,
            Some(row.user_id),
            "auth.refresh_reuse",
            Some("user"),
            Some(&row.user_id.to_string()),
            None,
            serde_json::json!({"family_id": row.family_id}),
        )
        .await;
        return Err(AppError::unauthorized(
            "invalid_credentials",
            "Refresh token reuse detected; all sessions were revoked",
        ));
    }
    if row.expires_at < Utc::now() {
        return Err(AppError::unauthorized(
            "invalid_credentials",
            "Refresh token has expired",
        ));
    }

    sqlx::query("UPDATE refresh_tokens SET revoked_at = now() WHERE id = $1")
        .bind(row.id)
        .execute(&mut *tx)
        .await?;

    let user = sqlx::query_as::<_, UserRecord>(
        "SELECT id, username, display_name, email, password_hash, role, is_active,
                token_version, created_at, deleted_at
         FROM users WHERE id = $1",
    )
    .bind(row.user_id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| AppError::unauthorized("invalid_credentials", "User no longer exists"))?;
    tx.commit().await?;

    if !user.is_active || user.deleted_at.is_some() {
        return Err(AppError::forbidden(
            "account_disabled",
            "This account is disabled",
        ));
    }

    let token = issue_session(&state, &user, &headers, row.family_id, Some(row.id)).await?;
    Ok(Json(token))
}

pub async fn logout(
    State(state): State<AppState>,
    user: AuthUser,
    Json(body): Json<LogoutRequest>,
) -> ApiResult<Json<serde_json::Value>> {
    if body.all_sessions {
        sqlx::query(
            "UPDATE refresh_tokens SET revoked_at = now()
             WHERE user_id = $1 AND revoked_at IS NULL",
        )
        .bind(user.id)
        .execute(&state.db)
        .await?;
        sqlx::query("UPDATE users SET token_version = token_version + 1 WHERE id = $1")
            .bind(user.id)
            .execute(&state.db)
            .await?;
    } else if let Some(token) = body.refresh_token {
        let hash = hash_refresh_token(&token);
        sqlx::query(
            "UPDATE refresh_tokens SET revoked_at = now()
             WHERE user_id = $1 AND token_hash = $2 AND revoked_at IS NULL",
        )
        .bind(user.id)
        .bind(&hash)
        .execute(&state.db)
        .await?;
    }
    audit::record(
        &state.db,
        Some(user.id),
        "auth.logout",
        Some("user"),
        Some(&user.id.to_string()),
        None,
        serde_json::json!({"all_sessions": body.all_sessions}),
    )
    .await;
    Ok(Json(serde_json::json!({"ok": true})))
}

pub async fn logout_all(
    State(state): State<AppState>,
    user: AuthUser,
) -> ApiResult<Json<serde_json::Value>> {
    logout(
        State(state),
        user,
        Json(LogoutRequest {
            refresh_token: None,
            all_sessions: true,
        }),
    )
    .await
}

pub async fn me(State(state): State<AppState>, user: AuthUser) -> ApiResult<Json<UserDto>> {
    let record = fetch_user_by_id(&state.db, user.id)
        .await?
        .ok_or_else(|| AppError::not_found("not_found", "User no longer exists"))?;
    Ok(Json(record.dto()))
}

pub async fn update_me(
    State(state): State<AppState>,
    user: AuthUser,
    Json(body): Json<UpdateProfileRequest>,
) -> ApiResult<Json<UserDto>> {
    if let Some(name) = &body.display_name {
        let name = name.trim();
        if name.is_empty() || name.len() > 80 {
            return Err(AppError::validation("display_name must be 1-80 characters"));
        }
        sqlx::query("UPDATE users SET display_name = $2, updated_at = now() WHERE id = $1")
            .bind(user.id)
            .bind(name)
            .execute(&state.db)
            .await?;
    }
    if let Some(email) = &body.email {
        let email = email.trim();
        let value = if email.is_empty() { None } else { Some(email) };
        if let Some(v) = value {
            if !v.contains('@') || v.len() > 254 {
                return Err(AppError::validation("email is not valid"));
            }
        }
        sqlx::query("UPDATE users SET email = $2::text::citext, updated_at = now() WHERE id = $1")
            .bind(user.id)
            .bind(value)
            .execute(&state.db)
            .await
            .map_err(|e| match e {
                sqlx::Error::Database(db) if db.is_unique_violation() => {
                    AppError::conflict("conflict", "That email is already in use")
                }
                other => other.into(),
            })?;
    }
    me(State(state), user).await
}

pub async fn change_password(
    State(state): State<AppState>,
    user: AuthUser,
    Json(body): Json<ChangePasswordRequest>,
) -> ApiResult<Json<serde_json::Value>> {
    validate_password(&body.new_password)?;
    let record = fetch_user_by_id(&state.db, user.id)
        .await?
        .ok_or_else(|| AppError::not_found("not_found", "User no longer exists"))?;
    if !verify_password(&record.password_hash, &body.current_password) {
        return Err(AppError::bad_request(
            "invalid_credentials",
            "Current password is incorrect",
        ));
    }
    let hash = hash_password(&body.new_password)
        .map_err(|e| AppError::internal(format!("password hashing failed: {e}")))?;
    sqlx::query(
        "UPDATE users SET password_hash = $2, token_version = token_version + 1,
                          updated_at = now()
         WHERE id = $1",
    )
    .bind(user.id)
    .bind(hash)
    .execute(&state.db)
    .await?;
    sqlx::query(
        "UPDATE refresh_tokens SET revoked_at = now()
         WHERE user_id = $1 AND revoked_at IS NULL",
    )
    .bind(user.id)
    .execute(&state.db)
    .await?;
    audit::record(
        &state.db,
        Some(user.id),
        "auth.password_changed",
        Some("user"),
        Some(&user.id.to_string()),
        None,
        serde_json::json!({}),
    )
    .await;
    Ok(Json(
        serde_json::json!({"ok": true, "reauth_required": true}),
    ))
}

#[derive(sqlx::FromRow, Serialize)]
pub struct SessionDto {
    pub id: Uuid,
    pub user_agent: Option<String>,
    pub ip: Option<String>,
    pub created_at: DateTime<Utc>,
    pub expires_at: DateTime<Utc>,
}

pub async fn sessions(
    State(state): State<AppState>,
    user: AuthUser,
) -> ApiResult<Json<Vec<SessionDto>>> {
    let rows = sqlx::query_as::<_, SessionDto>(
        "SELECT id, user_agent, host(ip) AS ip, created_at, expires_at
         FROM refresh_tokens
         WHERE user_id = $1 AND revoked_at IS NULL AND expires_at > now()
         ORDER BY created_at DESC",
    )
    .bind(user.id)
    .fetch_all(&state.db)
    .await?;
    Ok(Json(rows))
}

pub async fn revoke_session(
    State(state): State<AppState>,
    user: AuthUser,
    axum::extract::Path(session_id): axum::extract::Path<Uuid>,
) -> ApiResult<Json<serde_json::Value>> {
    let affected = sqlx::query(
        "UPDATE refresh_tokens SET revoked_at = now()
         WHERE id = $1 AND user_id = $2 AND revoked_at IS NULL",
    )
    .bind(session_id)
    .bind(user.id)
    .execute(&state.db)
    .await?
    .rows_affected();
    if affected == 0 {
        return Err(AppError::not_found("not_found", "Session not found"));
    }
    Ok(Json(serde_json::json!({"ok": true})))
}

/// Validate an access token from a query string (used by SSE handlers that
/// cannot set headers in every client).
pub fn verify_query_token(state: &AppState, token: &str) -> Result<Uuid, AppError> {
    let claims = verify_access_token(&state.cfg, token).map_err(|_| {
        AppError::unauthorized("invalid_credentials", "Access token is invalid or expired")
    })?;
    Ok(claims.sub)
}

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/connect", post(connect))
        .route("/auth/register", post(register))
        .route("/auth/login", post(login))
        .route("/auth/refresh", post(refresh))
        .route("/auth/logout", post(logout))
        .route("/auth/logout-all", post(logout_all))
        .route("/auth/me", get(me).patch(update_me))
        .route("/auth/password", post(change_password))
        .route("/auth/sessions", get(sessions))
        .route("/auth/sessions/{session_id}", delete(revoke_session))
}
