//! Feature flags stored in `server_settings`. Secrets never live here.

use serde_json::Value;
use sqlx::PgPool;
use uuid::Uuid;

use crate::error::AppError;

pub const REGISTRATION_ENABLED: &str = "registration_enabled";
pub const MAX_USERS: &str = "max_users";
pub const ALLOW_LOSSY_FALLBACK: &str = "allow_lossy_fallback";
pub const PREVIEW_TTL_HOURS: &str = "preview_ttl_hours";
pub const FETCH_CONCURRENCY: &str = "fetch_concurrency";
pub const RECHECK_SCHEDULE: &str = "recheck_schedule";
pub const MAINTENANCE_MODE: &str = "maintenance_mode";

pub async fn all(db: &PgPool) -> Result<serde_json::Map<String, Value>, AppError> {
    let rows: Vec<(String, Value)> = sqlx::query_as("SELECT key, value FROM server_settings")
        .fetch_all(db)
        .await?;
    Ok(rows.into_iter().collect())
}

pub async fn get(db: &PgPool, key: &str) -> Result<Option<Value>, AppError> {
    Ok(
        sqlx::query_scalar("SELECT value FROM server_settings WHERE key = $1")
            .bind(key)
            .fetch_optional(db)
            .await?,
    )
}

pub async fn get_bool(db: &PgPool, key: &str, default: bool) -> bool {
    match get(db, key).await {
        Ok(Some(Value::Bool(v))) => v,
        _ => default,
    }
}

pub async fn get_i64(db: &PgPool, key: &str, default: i64) -> i64 {
    match get(db, key).await {
        Ok(Some(Value::Number(n))) => n.as_i64().unwrap_or(default),
        _ => default,
    }
}

pub async fn get_string(db: &PgPool, key: &str, default: &str) -> String {
    match get(db, key).await {
        Ok(Some(Value::String(s))) => s,
        _ => default.to_string(),
    }
}

pub async fn set(
    db: &PgPool,
    key: &str,
    value: Value,
    updated_by: Option<Uuid>,
) -> Result<(), AppError> {
    sqlx::query(
        "INSERT INTO server_settings (key, value, updated_by, updated_at)
         VALUES ($1, $2, $3, now())
         ON CONFLICT (key) DO UPDATE SET value = EXCLUDED.value,
                                         updated_by = EXCLUDED.updated_by,
                                         updated_at = now()",
    )
    .bind(key)
    .bind(value)
    .bind(updated_by)
    .execute(db)
    .await?;
    Ok(())
}

/// Registration combines the env switch (boot-time policy) with the DB flag
/// (runtime admin switch).
pub async fn registration_enabled(db: &PgPool, env_default: bool) -> bool {
    env_default && get_bool(db, REGISTRATION_ENABLED, true).await
}

pub async fn maintenance_mode(db: &PgPool) -> bool {
    get_bool(db, MAINTENANCE_MODE, false).await
}
