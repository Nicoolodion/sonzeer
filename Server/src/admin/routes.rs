//! Administrator endpoints.

use axum::extract::{Path, Query, State};
use axum::http::HeaderMap;
use axum::routing::{get, post};
use axum::{Json, Router};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::admin::{maintenance, settings, stats};
use crate::audit;
use crate::auth::extractors::AdminUser;
use crate::auth::password::{hash_password, random_token};
use crate::catalog::search::Pagination;
use crate::error::{ApiResult, AppError};
use crate::jobs::kinds::JobKind;
use crate::jobs::queue::{self, JobRow};
use crate::rate_limit::client_ip;
use crate::state::AppState;

#[derive(Debug, Deserialize)]
pub struct UserListQuery {
    pub q: Option<String>,
    pub limit: Option<i64>,
    pub cursor: Option<String>,
}

#[derive(Debug, Serialize, sqlx::FromRow)]
pub struct AdminUserDto {
    pub id: Uuid,
    pub username: String,
    pub display_name: String,
    pub email: Option<String>,
    pub role: String,
    pub is_active: bool,
    pub created_at: DateTime<Utc>,
    pub last_login_at: Option<DateTime<Utc>>,
    pub deleted_at: Option<DateTime<Utc>>,
}

pub async fn list_users(
    State(state): State<AppState>,
    _admin: AdminUser,
    Query(query): Query<UserListQuery>,
) -> ApiResult<Json<serde_json::Value>> {
    let page = Pagination::parse(query.limit, query.cursor.as_deref());
    let q = query.q.as_deref().filter(|s| !s.is_empty());
    let rows = sqlx::query_as::<_, AdminUserDto>(
        r#"
        SELECT id, username, display_name, email, role, is_active,
               created_at, last_login_at, deleted_at
        FROM users
        WHERE ($1::text IS NULL OR username ILIKE '%' || $1 || '%'
               OR display_name ILIKE '%' || $1 || '%')
        ORDER BY created_at DESC
        LIMIT $2 OFFSET $3
        "#,
    )
    .bind(q)
    .bind(page.limit)
    .bind(page.offset)
    .fetch_all(&state.db)
    .await?;
    let next_cursor = page.next_cursor(rows.len());
    Ok(Json(
        serde_json::json!({"items": rows, "next_cursor": next_cursor}),
    ))
}

#[derive(Debug, Deserialize)]
pub struct CreateUserRequest {
    pub username: String,
    pub password: String,
    #[serde(default)]
    pub role: Option<String>,
    #[serde(default)]
    pub display_name: Option<String>,
    #[serde(default)]
    pub email: Option<String>,
}

pub async fn create_user(
    State(state): State<AppState>,
    admin: AdminUser,
    headers: HeaderMap,
    Json(body): Json<CreateUserRequest>,
) -> ApiResult<Json<AdminUserDto>> {
    let username = body.username.trim();
    if !(3..=32).contains(&username.len())
        || !username
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-' || c == '.')
    {
        return Err(AppError::validation("invalid username"));
    }
    if !(8..=128).contains(&body.password.len()) {
        return Err(AppError::validation("password must be 8-128 characters"));
    }
    let role = body.role.as_deref().unwrap_or("user");
    if role != "user" && role != "admin" {
        return Err(AppError::validation("role must be user or admin"));
    }
    let hash = hash_password(&body.password)
        .map_err(|e| AppError::internal(format!("password hashing failed: {e}")))?;
    let id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO users (id, username, display_name, email, password_hash, role)
         VALUES ($1, $2::text::citext, $3, $4::text::citext, $5, $6)",
    )
    .bind(id)
    .bind(username)
    .bind(body.display_name.unwrap_or_else(|| username.to_string()))
    .bind(body.email.filter(|e| !e.is_empty()))
    .bind(hash)
    .bind(role)
    .execute(&state.db)
    .await
    .map_err(|e| match e {
        sqlx::Error::Database(db) if db.is_unique_violation() => {
            AppError::conflict("conflict", "That username or email is already taken")
        }
        other => other.into(),
    })?;
    audit::record(
        &state.db,
        Some(admin.0.id),
        "admin.user_created",
        Some("user"),
        Some(&id.to_string()),
        Some(&client_ip(&headers, state.cfg.trust_proxy)),
        serde_json::json!({"username": username, "role": role}),
    )
    .await;
    let row = sqlx::query_as::<_, AdminUserDto>(
        "SELECT id, username, display_name, email, role, is_active, created_at,
                last_login_at, deleted_at FROM users WHERE id = $1",
    )
    .bind(id)
    .fetch_one(&state.db)
    .await?;
    Ok(Json(row))
}

pub async fn get_user(
    State(state): State<AppState>,
    _admin: AdminUser,
    Path(user_id): Path<Uuid>,
) -> ApiResult<Json<AdminUserDto>> {
    let row = sqlx::query_as::<_, AdminUserDto>(
        "SELECT id, username, display_name, email, role, is_active, created_at,
                last_login_at, deleted_at FROM users WHERE id = $1",
    )
    .bind(user_id)
    .fetch_optional(&state.db)
    .await?
    .ok_or_else(|| AppError::not_found("not_found", "User not found"))?;
    Ok(Json(row))
}

#[derive(Debug, Deserialize)]
pub struct PatchUserRequest {
    pub role: Option<String>,
    pub is_active: Option<bool>,
    pub display_name: Option<String>,
    pub email: Option<String>,
}

pub async fn patch_user(
    State(state): State<AppState>,
    admin: AdminUser,
    Path(user_id): Path<Uuid>,
    headers: HeaderMap,
    Json(body): Json<PatchUserRequest>,
) -> ApiResult<Json<AdminUserDto>> {
    let existing = sqlx::query_as::<_, AdminUserDto>(
        "SELECT id, username, display_name, email, role, is_active, created_at,
                last_login_at, deleted_at FROM users WHERE id = $1",
    )
    .bind(user_id)
    .fetch_optional(&state.db)
    .await?
    .ok_or_else(|| AppError::not_found("not_found", "User not found"))?;

    if let Some(role) = &body.role {
        if role != "user" && role != "admin" {
            return Err(AppError::validation("role must be user or admin"));
        }
        if role != &existing.role {
            return Err(AppError::validation(
                "user roles cannot be changed after creation",
            ));
        }
    }
    if admin.0.id == user_id {
        if body.role.as_deref() == Some("user") {
            return Err(AppError::validation("you cannot demote yourself"));
        }
        if body.is_active == Some(false) {
            return Err(AppError::validation("you cannot disable your own account"));
        }
    }

    let mut bump_tokens = false;
    if let Some(role) = &body.role {
        bump_tokens |= role != &existing.role;
    }
    if let Some(active) = body.is_active {
        bump_tokens |= !active && existing.is_active;
    }

    sqlx::query(
        "UPDATE users SET
            role = COALESCE($2, role),
            is_active = COALESCE($3, is_active),
            display_name = COALESCE($4, display_name),
            email = COALESCE($5::text::citext, email),
            token_version = token_version + $6,
            updated_at = now()
         WHERE id = $1",
    )
    .bind(user_id)
    .bind(body.role.as_deref())
    .bind(body.is_active)
    .bind(body.display_name.as_deref())
    .bind(body.email.as_deref())
    .bind(if bump_tokens { 1 } else { 0 })
    .execute(&state.db)
    .await?;

    if bump_tokens {
        sqlx::query(
            "UPDATE refresh_tokens SET revoked_at = now()
             WHERE user_id = $1 AND revoked_at IS NULL",
        )
        .bind(user_id)
        .execute(&state.db)
        .await?;
    }

    audit::record(
        &state.db,
        Some(admin.0.id),
        "admin.user_updated",
        Some("user"),
        Some(&user_id.to_string()),
        Some(&client_ip(&headers, state.cfg.trust_proxy)),
        serde_json::json!({
            "role": body.role, "is_active": body.is_active,
            "display_name": body.display_name, "email": body.email
        }),
    )
    .await;

    get_user(State(state), admin, Path(user_id)).await
}

#[derive(Debug, Deserialize)]
pub struct DeleteUserQuery {
    #[serde(default)]
    pub purge: bool,
}

pub async fn delete_user(
    State(state): State<AppState>,
    admin: AdminUser,
    Path(user_id): Path<Uuid>,
    Query(query): Query<DeleteUserQuery>,
    headers: HeaderMap,
) -> ApiResult<Json<serde_json::Value>> {
    if admin.0.id == user_id {
        return Err(AppError::validation("you cannot delete your own account"));
    }
    if query.purge {
        sqlx::query("DELETE FROM users WHERE id = $1")
            .bind(user_id)
            .execute(&state.db)
            .await?;
    } else {
        sqlx::query(
            "UPDATE users SET deleted_at = now(), is_active = false,
                              token_version = token_version + 1, updated_at = now()
             WHERE id = $1",
        )
        .bind(user_id)
        .execute(&state.db)
        .await?;
        sqlx::query(
            "UPDATE refresh_tokens SET revoked_at = now()
             WHERE user_id = $1 AND revoked_at IS NULL",
        )
        .bind(user_id)
        .execute(&state.db)
        .await?;
    }
    audit::record(
        &state.db,
        Some(admin.0.id),
        if query.purge {
            "admin.user_purged"
        } else {
            "admin.user_deleted"
        },
        Some("user"),
        Some(&user_id.to_string()),
        Some(&client_ip(&headers, state.cfg.trust_proxy)),
        serde_json::json!({}),
    )
    .await;
    Ok(Json(
        serde_json::json!({"deleted": true, "purged": query.purge}),
    ))
}

#[derive(Debug, Deserialize)]
pub struct ResetPasswordRequest {
    pub new_password: Option<String>,
}

pub async fn reset_password(
    State(state): State<AppState>,
    admin: AdminUser,
    Path(user_id): Path<Uuid>,
    headers: HeaderMap,
    Json(body): Json<ResetPasswordRequest>,
) -> ApiResult<Json<serde_json::Value>> {
    let password = body
        .new_password
        .filter(|p| !p.is_empty())
        .unwrap_or_else(|| random_token(12));
    if !(8..=128).contains(&password.len()) {
        return Err(AppError::validation("password must be 8-128 characters"));
    }
    let hash = hash_password(&password)
        .map_err(|e| AppError::internal(format!("password hashing failed: {e}")))?;
    let affected = sqlx::query(
        "UPDATE users SET password_hash = $2, token_version = token_version + 1,
                          updated_at = now()
         WHERE id = $1",
    )
    .bind(user_id)
    .bind(hash)
    .execute(&state.db)
    .await?
    .rows_affected();
    if affected == 0 {
        return Err(AppError::not_found("not_found", "User not found"));
    }
    sqlx::query(
        "UPDATE refresh_tokens SET revoked_at = now()
         WHERE user_id = $1 AND revoked_at IS NULL",
    )
    .bind(user_id)
    .execute(&state.db)
    .await?;
    audit::record(
        &state.db,
        Some(admin.0.id),
        "admin.password_reset",
        Some("user"),
        Some(&user_id.to_string()),
        Some(&client_ip(&headers, state.cfg.trust_proxy)),
        serde_json::json!({}),
    )
    .await;
    Ok(Json(serde_json::json!({"temporary_password": password})))
}

pub async fn get_settings(
    State(state): State<AppState>,
    _admin: AdminUser,
) -> ApiResult<Json<serde_json::Value>> {
    Ok(Json(serde_json::Value::Object(
        settings::all(&state.db).await?,
    )))
}

const WRITABLE_SETTINGS: &[&str] = &[
    settings::REGISTRATION_ENABLED,
    settings::MAX_USERS,
    settings::ALLOW_LOSSY_FALLBACK,
    settings::PREVIEW_TTL_HOURS,
    settings::FETCH_CONCURRENCY,
    settings::RECHECK_SCHEDULE,
    settings::MAINTENANCE_MODE,
];

pub async fn patch_settings(
    State(state): State<AppState>,
    admin: AdminUser,
    headers: HeaderMap,
    Json(body): Json<serde_json::Map<String, serde_json::Value>>,
) -> ApiResult<Json<serde_json::Value>> {
    for (key, value) in &body {
        if !WRITABLE_SETTINGS.contains(&key.as_str()) {
            return Err(AppError::validation(format!("unknown setting {key}")));
        }
        let valid = match key.as_str() {
            settings::REGISTRATION_ENABLED
            | settings::ALLOW_LOSSY_FALLBACK
            | settings::MAINTENANCE_MODE => value.is_boolean(),
            settings::MAX_USERS | settings::PREVIEW_TTL_HOURS | settings::FETCH_CONCURRENCY => {
                value.as_i64().is_some_and(|v| v >= 0)
            }
            settings::RECHECK_SCHEDULE => value.is_string(),
            _ => false,
        };
        if !valid {
            return Err(AppError::validation(format!("invalid value for {key}")));
        }
        settings::set(&state.db, key, value.clone(), Some(admin.0.id)).await?;
    }
    audit::record(
        &state.db,
        Some(admin.0.id),
        "admin.settings_updated",
        Some("server_settings"),
        None,
        Some(&client_ip(&headers, state.cfg.trust_proxy)),
        serde_json::Value::Object(body),
    )
    .await;
    get_settings(State(state), admin).await
}

pub async fn audit_log(
    State(state): State<AppState>,
    _admin: AdminUser,
    Query(query): Query<UserListQuery>,
) -> ApiResult<Json<serde_json::Value>> {
    let page = Pagination::parse(query.limit, query.cursor.as_deref());
    let rows = sqlx::query_as::<
        _,
        (
            i64,
            Option<Uuid>,
            String,
            Option<String>,
            Option<String>,
            Option<String>,
            serde_json::Value,
            DateTime<Utc>,
        ),
    >(
        "SELECT id, actor_user_id, action, target_type, target_id, host(ip), metadata, created_at
         FROM audit_log ORDER BY id DESC LIMIT $1 OFFSET $2",
    )
    .bind(page.limit)
    .bind(page.offset)
    .fetch_all(&state.db)
    .await?;
    let items: Vec<serde_json::Value> = rows
        .into_iter()
        .map(|(id, actor, action, tt, tid, ip, metadata, created_at)| {
            serde_json::json!({
                "id": id, "actor_user_id": actor, "action": action,
                "target_type": tt, "target_id": tid, "ip": ip,
                "metadata": metadata, "created_at": created_at
            })
        })
        .collect();
    let next_cursor = page.next_cursor(items.len());
    Ok(Json(
        serde_json::json!({"items": items, "next_cursor": next_cursor}),
    ))
}

pub async fn admin_stats(
    State(state): State<AppState>,
    admin: AdminUser,
) -> ApiResult<Json<serde_json::Value>> {
    Ok(Json(stats::overview(&state, admin.0.id).await?))
}

pub async fn admin_storage(
    State(state): State<AppState>,
    _admin: AdminUser,
) -> ApiResult<Json<serde_json::Value>> {
    Ok(Json(stats::storage(&state).await?))
}

#[derive(Debug, Deserialize)]
pub struct AdminJobsQuery {
    pub status: Option<String>,
    pub kind: Option<String>,
    pub limit: Option<i64>,
}

pub async fn admin_jobs(
    State(state): State<AppState>,
    _admin: AdminUser,
    Query(query): Query<AdminJobsQuery>,
) -> ApiResult<Json<Vec<JobRow>>> {
    let jobs = queue::list_all(
        &state.db,
        query.status.as_deref(),
        query.kind.as_deref(),
        query.limit.unwrap_or(100),
    )
    .await?;
    Ok(Json(jobs))
}

pub async fn scan_library(
    State(state): State<AppState>,
    _admin: AdminUser,
) -> ApiResult<Json<serde_json::Value>> {
    Ok(Json(maintenance::scan_library(&state).await?))
}

pub async fn cleanup_previews(
    State(state): State<AppState>,
    admin: AdminUser,
) -> ApiResult<Json<JobRow>> {
    Ok(Json(
        queue::enqueue(
            &state.db,
            JobKind::CleanupPreviews,
            Some(admin.0.id),
            serde_json::json!({}),
            None,
        )
        .await?,
    ))
}

pub async fn recheck_all(
    State(state): State<AppState>,
    admin: AdminUser,
) -> ApiResult<Json<JobRow>> {
    Ok(Json(
        queue::enqueue(
            &state.db,
            JobKind::RecheckLossless,
            Some(admin.0.id),
            serde_json::json!({"limit": 200}),
            Some(200),
        )
        .await?,
    ))
}

#[derive(Debug, Deserialize)]
pub struct MergeTracksRequest {
    pub target_id: Uuid,
    pub source_id: Uuid,
}

pub async fn merge_tracks(
    State(state): State<AppState>,
    admin: AdminUser,
    headers: HeaderMap,
    Json(body): Json<MergeTracksRequest>,
) -> ApiResult<Json<serde_json::Value>> {
    if body.target_id == body.source_id {
        return Err(AppError::validation("cannot merge a track into itself"));
    }
    let mut tx = state.db.begin().await?;
    // Remove source playlist entries that collide with the target.
    sqlx::query(
        "DELETE FROM playlist_tracks pt
         WHERE pt.track_id = $1
           AND EXISTS (SELECT 1 FROM playlist_tracks t
                       WHERE t.playlist_id = pt.playlist_id AND t.track_id = $2)",
    )
    .bind(body.source_id)
    .bind(body.target_id)
    .execute(&mut *tx)
    .await?;
    sqlx::query("UPDATE playlist_tracks SET track_id = $2 WHERE track_id = $1")
        .bind(body.source_id)
        .bind(body.target_id)
        .execute(&mut *tx)
        .await?;
    // user_library collisions.
    sqlx::query(
        "DELETE FROM user_library ul
         WHERE ul.track_id = $1
           AND EXISTS (SELECT 1 FROM user_library t
                       WHERE t.user_id = ul.user_id AND t.track_id = $2)",
    )
    .bind(body.source_id)
    .bind(body.target_id)
    .execute(&mut *tx)
    .await?;
    sqlx::query("UPDATE user_library SET track_id = $2 WHERE track_id = $1")
        .bind(body.source_id)
        .bind(body.target_id)
        .execute(&mut *tx)
        .await?;
    sqlx::query("UPDATE play_history SET track_id = $2 WHERE track_id = $1")
        .bind(body.source_id)
        .bind(body.target_id)
        .execute(&mut *tx)
        .await?;
    sqlx::query("UPDATE previews SET track_id = $2 WHERE track_id = $1")
        .bind(body.source_id)
        .bind(body.target_id)
        .execute(&mut *tx)
        .await?;
    sqlx::query("UPDATE audio_files SET track_id = $2 WHERE track_id = $1")
        .bind(body.source_id)
        .bind(body.target_id)
        .execute(&mut *tx)
        .await?;
    sqlx::query("DELETE FROM tracks WHERE id = $1")
        .bind(body.source_id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    audit::record(
        &state.db,
        Some(admin.0.id),
        "admin.tracks_merged",
        Some("track"),
        Some(&body.target_id.to_string()),
        Some(&client_ip(&headers, state.cfg.trust_proxy)),
        serde_json::json!({"source_id": body.source_id}),
    )
    .await;
    Ok(Json(serde_json::json!({"merged": true})))
}

pub async fn sync_issues(
    State(state): State<AppState>,
    _admin: AdminUser,
    Query(query): Query<UserListQuery>,
) -> ApiResult<Json<serde_json::Value>> {
    let limit = query.limit.unwrap_or(100).clamp(1, 500);
    let rows = sqlx::query_as::<_, (Uuid, Uuid, Option<Uuid>, String, String, DateTime<Utc>)>(
        "SELECT id, playlist_id, track_id, kind, message, created_at
         FROM spotify_sync_issues WHERE resolved_at IS NULL
         ORDER BY created_at DESC LIMIT $1",
    )
    .bind(limit)
    .fetch_all(&state.db)
    .await?;
    let items: Vec<serde_json::Value> = rows
        .into_iter()
        .map(|(id, playlist_id, track_id, kind, message, created_at)| {
            serde_json::json!({
                "id": id, "playlist_id": playlist_id, "track_id": track_id,
                "kind": kind, "message": message, "created_at": created_at
            })
        })
        .collect();
    Ok(Json(serde_json::json!({"items": items})))
}

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/admin/users", get(list_users).post(create_user))
        .route(
            "/admin/users/{user_id}",
            get(get_user).patch(patch_user).delete(delete_user),
        )
        .route(
            "/admin/users/{user_id}/reset-password",
            post(reset_password),
        )
        .route("/admin/settings", get(get_settings).patch(patch_settings))
        .route("/admin/audit-log", get(audit_log))
        .route("/admin/stats", get(admin_stats))
        .route("/admin/storage", get(admin_storage))
        .route("/admin/jobs", get(admin_jobs))
        .route("/admin/library/scan", post(scan_library))
        .route(
            "/admin/maintenance/cleanup-previews",
            post(cleanup_previews),
        )
        .route("/admin/maintenance/recheck-lossless", post(recheck_all))
        .route("/admin/tracks/merge", post(merge_tracks))
        .route("/admin/spotify/sync-issues", get(sync_issues))
}
