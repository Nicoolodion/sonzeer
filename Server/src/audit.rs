//! Audit trail for authentication events and admin mutations.

use serde_json::Value;
use sqlx::PgPool;
use uuid::Uuid;

pub async fn record(
    db: &PgPool,
    actor: Option<Uuid>,
    action: &str,
    target_type: Option<&str>,
    target_id: Option<&str>,
    ip: Option<&str>,
    metadata: Value,
) {
    let ip = ip.filter(|value| value.parse::<std::net::IpAddr>().is_ok());
    if let Err(e) = sqlx::query(
        "INSERT INTO audit_log (actor_user_id, action, target_type, target_id, ip, metadata)
         VALUES ($1, $2, $3, $4, $5::text::inet, $6)",
    )
    .bind(actor)
    .bind(action)
    .bind(target_type)
    .bind(target_id)
    .bind(ip)
    .bind(metadata)
    .execute(db)
    .await
    {
        tracing::warn!(error = %e, action, "audit insert failed");
    }
}
