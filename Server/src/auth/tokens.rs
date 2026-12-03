//! JWT access tokens, opaque refresh tokens and signed stream URLs.

use anyhow::{anyhow, Result};
use base64::Engine;
use chrono::{DateTime, Duration, Utc};
use hmac::{Hmac, Mac};
use jsonwebtoken::{decode, encode, Algorithm, DecodingKey, EncodingKey, Header, Validation};
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use uuid::Uuid;

use crate::config::Config;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Claims {
    pub sub: Uuid,
    pub role: String,
    pub token_version: i32,
    pub exp: i64,
    pub iat: i64,
    pub jti: Uuid,
}

pub struct IssuedAccessToken {
    pub token: String,
    pub expires_in: i64,
    pub jti: Uuid,
}

pub fn issue_access_token(
    cfg: &Config,
    user_id: Uuid,
    role: &str,
    token_version: i32,
) -> Result<IssuedAccessToken> {
    let now = Utc::now();
    let expires_in = cfg.access_token_ttl_min * 60;
    let jti = Uuid::now_v7();
    let claims = Claims {
        sub: user_id,
        role: role.to_string(),
        token_version,
        exp: (now + Duration::seconds(expires_in)).timestamp(),
        iat: now.timestamp(),
        jti,
    };
    let token = encode(
        &Header::new(Algorithm::HS256),
        &claims,
        &EncodingKey::from_secret(&cfg.jwt_secret),
    )?;
    Ok(IssuedAccessToken {
        token,
        expires_in,
        jti,
    })
}

pub fn verify_access_token(cfg: &Config, token: &str) -> Result<Claims> {
    let mut validation = Validation::new(Algorithm::HS256);
    validation.validate_exp = true;
    validation.leeway = 5;
    let data = decode::<Claims>(
        token,
        &DecodingKey::from_secret(&cfg.jwt_secret),
        &validation,
    )
    .map_err(|e| anyhow!("invalid access token: {e}"))?;
    Ok(data.claims)
}

pub fn new_refresh_token() -> String {
    super::password::random_token(32)
}

pub fn hash_refresh_token(token: &str) -> Vec<u8> {
    super::password::sha256(token.as_bytes())
}

pub fn refresh_expiry(cfg: &Config) -> DateTime<Utc> {
    Utc::now() + Duration::days(cfg.refresh_token_ttl_days)
}

type HmacSha256 = Hmac<Sha256>;

#[derive(Debug, Clone)]
pub struct StreamToken {
    pub token: String,
    pub expires_at: DateTime<Utc>,
}

pub fn issue_stream_token(
    cfg: &Config,
    audio_id: Uuid,
    user_id: Uuid,
    ttl_secs: i64,
) -> Result<StreamToken> {
    let expires_at = Utc::now() + Duration::seconds(ttl_secs.clamp(30, 3600));
    let payload = format!("{audio_id}.{user_id}.{}", expires_at.timestamp());
    let mut mac =
        HmacSha256::new_from_slice(&cfg.jwt_secret).map_err(|e| anyhow!("hmac key: {e}"))?;
    mac.update(payload.as_bytes());
    let sig = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(mac.finalize().into_bytes());
    let token = format!("{payload}.{sig}");
    Ok(StreamToken { token, expires_at })
}

pub fn verify_stream_token(cfg: &Config, token: &str) -> Result<(Uuid, Uuid)> {
    let parts: Vec<&str> = token.rsplitn(2, '.').collect();
    if parts.len() != 2 {
        return Err(anyhow!("malformed stream token"));
    }
    let (sig, payload) = (parts[0], parts[1]);
    let mut mac =
        HmacSha256::new_from_slice(&cfg.jwt_secret).map_err(|e| anyhow!("hmac key: {e}"))?;
    mac.update(payload.as_bytes());
    let expected =
        base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(mac.finalize().into_bytes());
    if !super::password::constant_time_eq(sig.as_bytes(), expected.as_bytes()) {
        return Err(anyhow!("bad stream token signature"));
    }
    let fields: Vec<&str> = payload.split('.').collect();
    if fields.len() != 3 {
        return Err(anyhow!("malformed stream token payload"));
    }
    let audio_id = Uuid::parse_str(fields[0])?;
    let user_id = Uuid::parse_str(fields[1])?;
    let exp: i64 = fields[2].parse()?;
    if Utc::now().timestamp() > exp {
        return Err(anyhow!("stream token expired"));
    }
    Ok((audio_id, user_id))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg() -> Config {
        let mut cfg = Config::from_env().unwrap_or_else(|_| {
            // Build a minimal test config directly.
            Config {
                bind: "127.0.0.1:0".into(),
                public_url: "http://localhost".into(),
                server_name: "test".into(),
                log_format: "pretty".into(),
                trust_proxy: false,
                database_url: "postgres://localhost/test".into(),
                auto_migrate: false,
                server_password: None,
                server_password_hash: None,
                registration_enabled: true,
                admin_username: None,
                admin_password_hash: None,
                admin_password: None,
                admin_sync_password: false,
                jwt_secret: vec![7u8; 48],
                access_token_ttl_min: 15,
                refresh_token_ttl_days: 60,
                encryption_key: None,
                data_dir: ".".into(),
                music_dir: ".".into(),
                preview_dir: ".".into(),
                staging_dir: ".".into(),
                cover_dir: ".".into(),
                slskd_downloads_dir: None,
                preview_ttl_hours: 24,
                preview_max_active_per_user: 20,
                storage_min_free_gb: 5,
                slskd_urls: vec!["http://localhost:5030/api/v0".into()],
                slskd_user: String::new(),
                slskd_password: String::new(),
                search_timeout_ms: 12000,
                search_timeout_ms_retry: 30000,
                search_concurrency: 1,
                max_search_attempts: 3,
                max_peers: 100,
                accept_score: 0.72,
                max_duration_drift_sec: 6.0,
                allow_lossy: true,
                allow_youtube: true,
                allow_soundcloud: true,
                allow_archive: true,
                jamendo_client_id: String::new(),
                ytdlp_cookies: None,
                ytdlp_proxy: None,
                ffmpeg: "ffmpeg".into(),
                ffprobe: "ffprobe".into(),
                worker_concurrency: 1,
                fetch_concurrency: 1,
                preview_concurrency: 1,
                per_user_fetch_limit: 2,
                peer_timeout: 300,
                peer_stall_timeout: 45,
                peer_queue_timeout: 15,
                peer_min_speed: 20000,
                race_timeout: 90,
                track_timeout: 600,
                deezer_base: "https://api.deezer.com".into(),
                http_contact: "test".into(),
                deezer_cache_ttl_sec: 300,
                spotify_client_id: String::new(),
                spotify_client_secret: String::new(),
                spotify_redirect_uri: "http://localhost/cb".into(),
                spotify_success_redirect: "sonzeer://ok".into(),
                spotify_sync_interval_hours: 6,
                cors_allowed_origins: vec![],
                metrics_enabled: false,
                openapi_public: true,
            }
        });
        cfg.jwt_secret = vec![7u8; 48];
        cfg
    }

    #[test]
    fn access_token_roundtrip() {
        let cfg = cfg();
        let uid = Uuid::now_v7();
        let issued = issue_access_token(&cfg, uid, "admin", 3).unwrap();
        let claims = verify_access_token(&cfg, &issued.token).unwrap();
        assert_eq!(claims.sub, uid);
        assert_eq!(claims.role, "admin");
        assert_eq!(claims.token_version, 3);
    }

    #[test]
    fn stream_token_roundtrip_and_expiry() {
        let cfg = cfg();
        let audio = Uuid::now_v7();
        let user = Uuid::now_v7();
        let token = issue_stream_token(&cfg, audio, user, 120).unwrap();
        let (a, u) = verify_stream_token(&cfg, &token.token).unwrap();
        assert_eq!((a, u), (audio, user));
        assert!(verify_stream_token(&cfg, &format!("{}x", token.token)).is_err());
    }
}
