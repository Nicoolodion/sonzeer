//! Cover lookup and byte serving.

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::time::Duration;

use axum::response::Response;
use futures_util::StreamExt;
use sqlx::PgPool;
use uuid::Uuid;

use crate::error::AppError;
use crate::state::AppState;
use crate::storage::paths;
use crate::storage::stream::bytes_response;

/// Hard cap for a single cover download.
pub const MAX_COVER_BYTES: usize = 8 * 1024 * 1024;

/// Only raster formats the client can decode. In particular SVG is excluded:
/// it is executable markup and must never be served from the API origin.
const ALLOWED_COVER_MIME: &[&str] = &[
    "image/jpeg",
    "image/jpg",
    "image/png",
    "image/webp",
    "image/gif",
];

fn blocked_v4(ip: Ipv4Addr) -> bool {
    let octets = ip.octets();
    ip.is_private()
        || ip.is_loopback()
        || ip.is_link_local()
        || ip.is_broadcast()
        || ip.is_documentation()
        || ip.is_unspecified()
        || ip.is_multicast()
        // 100.64.0.0/10 carrier-grade NAT, 192.0.0.0/24, 198.18.0.0/15
        // benchmarking and 240.0.0.0/4 reserved space.
        || (octets[0] == 100 && (64..=127).contains(&octets[1]))
        || (octets[0] == 192 && octets[1] == 0 && octets[2] == 0)
        || (octets[0] == 198 && (octets[1] == 18 || octets[1] == 19))
        || octets[0] >= 240
}

fn blocked_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => blocked_v4(ip),
        IpAddr::V6(ip) => {
            ip.is_loopback()
                || ip.is_unspecified()
                || ip.is_multicast()
                || ip.is_unique_local()
                || ip.is_unicast_link_local()
                || ip.to_ipv4_mapped().is_some_and(blocked_v4)
        }
    }
}

fn safe_cover_url(raw: &str) -> Option<reqwest::Url> {
    let url = reqwest::Url::parse(raw.trim()).ok()?;
    if url.scheme() != "https" || url.host_str().is_none() {
        return None;
    }
    if !url.username().is_empty() || url.password().is_some() {
        return None;
    }
    Some(url)
}

async fn public_addresses(host: &str, port: u16) -> Option<Vec<SocketAddr>> {
    let addresses: Vec<SocketAddr> = match host.parse::<IpAddr>() {
        Ok(ip) => vec![SocketAddr::new(ip, port)],
        Err(_) => tokio::net::lookup_host((host, port)).await.ok()?.collect(),
    };
    if addresses.is_empty() || addresses.iter().any(|addr| blocked_ip(addr.ip())) {
        return None;
    }
    Some(addresses)
}

/// Download a cover from a provider URL with SSRF protections.
///
/// Only HTTPS is accepted, every resolved address must be public, redirects are
/// not followed and the body is capped while streaming. Returns `None` on any
/// validation or network failure so callers can fall back to cached artwork.
pub async fn fetch_cover_bytes(raw_url: &str) -> Option<(Vec<u8>, String)> {
    let url = safe_cover_url(raw_url)?;
    let host = url.host_str()?.to_string();
    let port = url.port_or_known_default()?;
    let addresses = public_addresses(&host, port).await?;

    // Pin each attempt to one validated address so a second DNS answer cannot
    // move the request to a private target. Try a few addresses for hosts that
    // publish both IPv4 and IPv6 and where one family is unreachable.
    for pinned in addresses.into_iter().take(3) {
        let client = match reqwest::Client::builder()
            .user_agent(format!("Sonzeer/{}", env!("CARGO_PKG_VERSION")))
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(10))
            .resolve(&host, pinned)
            .build()
        {
            Ok(client) => client,
            Err(_) => continue,
        };
        match fetch_cover_from(&client, &url).await {
            Ok(Some(result)) => return Some(result),
            // The host answered but the content is unusable; another address
            // would return the same thing.
            Ok(None) => return None,
            Err(()) => continue,
        }
    }
    None
}

async fn fetch_cover_from(
    client: &reqwest::Client,
    url: &reqwest::Url,
) -> Result<Option<(Vec<u8>, String)>, ()> {
    let response = client.get(url.clone()).send().await.map_err(|_| ())?;
    if !response.status().is_success() {
        return Ok(None);
    }
    if response
        .content_length()
        .is_some_and(|length| length > MAX_COVER_BYTES as u64)
    {
        return Ok(None);
    }
    let mime = response
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or("image/jpeg")
        .split(';')
        .next()
        .unwrap_or("image/jpeg")
        .trim()
        .to_ascii_lowercase();
    if !ALLOWED_COVER_MIME.contains(&mime.as_str()) {
        return Ok(None);
    }

    let mut bytes = Vec::new();
    let mut stream = response.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|_| ())?;
        if bytes.len() + chunk.len() > MAX_COVER_BYTES {
            return Ok(None);
        }
        bytes.extend_from_slice(&chunk);
    }
    if bytes.is_empty() {
        return Ok(None);
    }
    Ok(Some((bytes, mime)))
}

#[derive(sqlx::FromRow)]
struct CoverRow {
    storage_path: String,
    mime: String,
    content_hash: String,
}

pub async fn cover_id_for_track(db: &PgPool, track_id: Uuid) -> Result<Option<Uuid>, AppError> {
    Ok(sqlx::query_scalar::<_, Option<Uuid>>(
        "SELECT COALESCE(t.cover_id, a.cover_id, ar.image_cover_id)
         FROM tracks t
         LEFT JOIN albums a ON a.id = t.album_id
         LEFT JOIN artists ar ON ar.id = t.primary_artist_id
         WHERE t.id = $1",
    )
    .bind(track_id)
    .fetch_optional(db)
    .await?
    .flatten())
}

pub async fn cover_id_for_album(db: &PgPool, album_id: Uuid) -> Result<Option<Uuid>, AppError> {
    Ok(sqlx::query_scalar::<_, Option<Uuid>>(
        "SELECT COALESCE(a.cover_id, ar.image_cover_id)
         FROM albums a LEFT JOIN artists ar ON ar.id = a.primary_artist_id
         WHERE a.id = $1",
    )
    .bind(album_id)
    .fetch_optional(db)
    .await?
    .flatten())
}

pub async fn cover_id_for_artist(db: &PgPool, artist_id: Uuid) -> Result<Option<Uuid>, AppError> {
    Ok(
        sqlx::query_scalar::<_, Option<Uuid>>("SELECT image_cover_id FROM artists WHERE id = $1")
            .bind(artist_id)
            .fetch_optional(db)
            .await?
            .flatten(),
    )
}

pub async fn serve_cover(state: &AppState, cover_id: Option<Uuid>) -> Result<Response, AppError> {
    let Some(cover_id) = cover_id else {
        return Err(AppError::not_found(
            "not_found",
            "No cover art is available",
        ));
    };
    let row = sqlx::query_as::<_, CoverRow>(
        "SELECT storage_path, mime, content_hash FROM covers WHERE id = $1",
    )
    .bind(cover_id)
    .fetch_optional(&state.db)
    .await?
    .ok_or_else(|| AppError::not_found("not_found", "No cover art is available"))?;
    let path = state.storage.absolute(&row.storage_path);
    let bytes = tokio::fs::read(path)
        .await
        .map_err(|_| AppError::not_found("not_found", "Cover file is missing"))?;
    Ok(bytes_response(
        &row.mime,
        &format!("\"{}\"", row.content_hash),
        bytes,
    ))
}

/// Download and attach a cover immediately after a remote track is resolved,
/// so the library list has artwork without waiting for the acquisition job.
/// Best effort: any network or validation failure leaves the track unchanged.
pub async fn ensure_track_cover(
    state: &AppState,
    track_id: Uuid,
    cover_url: Option<&str>,
) -> Result<(), AppError> {
    let Some(url) = cover_url.map(str::trim).filter(|u| !u.is_empty()) else {
        return Ok(());
    };
    if cover_id_for_track(&state.db, track_id).await?.is_some() {
        return Ok(());
    }
    let Some((bytes, mime)) = fetch_cover_bytes(url).await else {
        return Ok(());
    };
    let hash = blake3::hash(&bytes).to_hex().to_string();
    let key = paths::cover_key(&hash);
    if !state.storage.exists(&key).await {
        if let Some(parent) = state.storage.absolute(&key).parent() {
            let _ = tokio::fs::create_dir_all(parent).await;
        }
        if tokio::fs::write(state.storage.absolute(&key), &bytes)
            .await
            .is_err()
        {
            return Ok(());
        }
    }
    let cover_id = store_cover(state, &hash, &key, &mime, Some(url)).await?;
    sqlx::query("UPDATE tracks SET cover_id = COALESCE(cover_id, $2) WHERE id = $1")
        .bind(track_id)
        .bind(cover_id)
        .execute(&state.db)
        .await?;
    Ok(())
}

/// Store a cover from a downloaded URL. Used by acquisition and backfill.
pub async fn store_cover(
    state: &AppState,
    content_hash: &str,
    storage_path: &str,
    mime: &str,
    source_url: Option<&str>,
) -> Result<Uuid, AppError> {
    if let Some(id) = sqlx::query_scalar::<_, Uuid>("SELECT id FROM covers WHERE content_hash = $1")
        .bind(content_hash)
        .fetch_optional(&state.db)
        .await?
    {
        return Ok(id);
    }
    let id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO covers (id, content_hash, storage_path, mime, source_url)
         VALUES ($1, $2, $3, $4, $5)
         ON CONFLICT (content_hash) DO NOTHING",
    )
    .bind(id)
    .bind(content_hash)
    .bind(storage_path)
    .bind(mime)
    .bind(source_url)
    .execute(&state.db)
    .await?;
    Ok(
        sqlx::query_scalar::<_, Uuid>("SELECT id FROM covers WHERE content_hash = $1")
            .bind(content_hash)
            .fetch_one(&state.db)
            .await?,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_private_and_special_addresses() {
        for address in [
            "127.0.0.1",
            "10.1.2.3",
            "172.16.0.1",
            "192.168.1.1",
            "169.254.169.254",
            "100.64.0.1",
            "0.0.0.0",
            "::1",
            "fc00::1",
            "fe80::1",
            "::ffff:127.0.0.1",
        ] {
            assert!(
                blocked_ip(address.parse().unwrap()),
                "{address} must be blocked"
            );
        }
        for address in ["8.8.8.8", "1.1.1.1", "2606:4700:4700::1111"] {
            assert!(
                !blocked_ip(address.parse().unwrap()),
                "{address} must stay allowed"
            );
        }
    }

    #[test]
    fn accepts_only_https_without_credentials() {
        assert!(safe_cover_url("https://cdns-images.dzcdn.net/images/cover/x.jpg").is_some());
        assert!(safe_cover_url("http://cdns-images.dzcdn.net/images/cover/x.jpg").is_none());
        assert!(safe_cover_url("https://user:secret@example.com/x.jpg").is_none());
        assert!(safe_cover_url("not a url").is_none());
    }
}
