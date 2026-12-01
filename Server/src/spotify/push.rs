//! Push local playlist state to Spotify, recording per-track issues.

use anyhow::{anyhow, Result};
use reqwest::Method;
use serde_json::{json, Value};
use uuid::Uuid;

use crate::acquisition::identity::fold;
use crate::fuzzy::token_set_ratio;
use crate::jobs::events;
use crate::jobs::queue::JobRow;
use crate::spotify::client;
use crate::state::AppState;

#[derive(sqlx::FromRow)]
struct LocalTrack {
    track_id: Uuid,
    spotify_uri: Option<String>,
    spotify_id: Option<String>,
    title: String,
    artist: Option<String>,
    duration_ms: Option<i32>,
    isrc: Option<String>,
}

async fn insert_issue(
    state: &AppState,
    playlist_id: Uuid,
    track_id: Uuid,
    kind: &str,
    message: &str,
) {
    let _ = sqlx::query(
        "INSERT INTO spotify_sync_issues (id, playlist_id, track_id, kind, message)
         VALUES ($1, $2, $3, $4, $5)",
    )
    .bind(Uuid::now_v7())
    .bind(playlist_id)
    .bind(track_id)
    .bind(kind)
    .bind(message)
    .execute(&state.db)
    .await;
}

fn artist_matches(want: &str, items: &Value) -> bool {
    items
        .as_array()
        .map(|arr| {
            arr.iter().any(|a| {
                a.get("name")
                    .and_then(|n| n.as_str())
                    .map(|name| token_set_ratio(&fold(want), &fold(name)) > 70.0)
                    .unwrap_or(false)
            })
        })
        .unwrap_or(false)
}

fn pick_search_match(item: &LocalTrack, value: &Value) -> Option<String> {
    let candidates = value
        .get("tracks")
        .and_then(|t| t.get("items"))
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    let want_title = fold(&item.title);
    let want_artist = fold(item.artist.as_deref().unwrap_or(""));
    let want_duration = item.duration_ms.unwrap_or(0) as f64;
    let mut scored: Vec<(f64, String)> = Vec::new();
    for c in candidates {
        let title = c.get("name").and_then(|v| v.as_str()).unwrap_or("");
        let duration = c.get("duration_ms").and_then(|v| v.as_f64()).unwrap_or(0.0);
        if want_duration > 0.0 && duration > 0.0 && (duration - want_duration).abs() > 6000.0 {
            continue;
        }
        let title_score = token_set_ratio(&want_title, &fold(title));
        let artist_ok = want_artist.is_empty()
            || artist_matches(
                item.artist.as_deref().unwrap_or(""),
                &json!(c.get("artists").cloned().unwrap_or(Value::Null)),
            );
        if title_score <= 80.0 || !artist_ok {
            continue;
        }
        if let Some(id) = c.get("id").and_then(|v| v.as_str()) {
            scored.push((title_score, format!("spotify:track:{id}")));
        }
    }
    scored.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
    scored.into_iter().next().map(|(_, uri)| uri)
}

async fn resolve_uri(
    state: &AppState,
    token: &str,
    item: &LocalTrack,
) -> Result<Option<String>, crate::error::AppError> {
    if let Some(uri) = &item.spotify_uri {
        if uri.starts_with("spotify:track:") {
            return Ok(Some(uri.clone()));
        }
    }
    if let Some(id) = &item.spotify_id {
        return Ok(Some(format!("spotify:track:{id}")));
    }
    if let Some(isrc) = &item.isrc {
        let url = format!(
            "{}/search?q=isrc%3A{}&type=track&limit=5",
            client::API_BASE,
            urlencoding::encode(isrc)
        );
        let value = client::get_json(state, token, &url).await?;
        if let Some(uri) = pick_search_match(item, &value) {
            return Ok(Some(uri));
        }
    }
    let q = format!(
        "track:{} artist:{}",
        item.title,
        item.artist.as_deref().unwrap_or("")
    );
    let url = format!(
        "{}/search?q={}&type=track&limit=5",
        client::API_BASE,
        urlencoding::encode(&q)
    );
    let value = client::get_json(state, token, &url).await?;
    Ok(pick_search_match(item, &value))
}

pub async fn run_push(state: &AppState, job: &JobRow) -> Result<Value> {
    let user_id = job
        .user_id
        .ok_or_else(|| anyhow!("push job requires a user"))?;
    let playlist_id: Uuid = job
        .payload
        .get("playlist_id")
        .and_then(|v| v.as_str())
        .and_then(|s| Uuid::parse_str(s).ok())
        .ok_or_else(|| anyhow!("push job requires playlist_id"))?;

    let spotify_id: String = sqlx::query_scalar::<_, Option<String>>(
        "SELECT spotify_playlist_id FROM playlists WHERE id = $1",
    )
    .bind(playlist_id)
    .fetch_optional(&state.db)
    .await?
    .flatten()
    .ok_or_else(|| anyhow!("playlist is not linked to Spotify"))?;

    let (_, token) = client::ensure_session(state, user_id)
        .await
        .map_err(|e| anyhow!("Spotify session unavailable: {e}"))?;

    let tracks = sqlx::query_as::<_, LocalTrack>(
        r#"
        SELECT pt.track_id, pt.spotify_uri, t.spotify_id, t.title,
               ar.name AS artist, t.duration_ms, t.isrc
        FROM playlist_tracks pt
        JOIN tracks t ON t.id = pt.track_id
        LEFT JOIN artists ar ON ar.id = t.primary_artist_id
        WHERE pt.playlist_id = $1 AND pt.removed_on_spotify_at IS NULL
        ORDER BY pt.position
        "#,
    )
    .bind(playlist_id)
    .fetch_all(&state.db)
    .await?;

    let mut uris: Vec<String> = Vec::new();
    let mut issues = 0u64;
    for (index, track) in tracks.iter().enumerate() {
        match resolve_uri(state, &token, track).await {
            Ok(Some(uri)) => {
                if !uris.contains(&uri) {
                    uris.push(uri.clone());
                }
                let _ = sqlx::query(
                    "UPDATE playlist_tracks SET spotify_uri = COALESCE(spotify_uri, $3)
                     WHERE playlist_id = $1 AND track_id = $2",
                )
                .bind(playlist_id)
                .bind(track.track_id)
                .bind(uri)
                .execute(&state.db)
                .await;
            }
            Ok(None) => {
                insert_issue(
                    state,
                    playlist_id,
                    track.track_id,
                    "track_not_found",
                    "no confident Spotify match for this track",
                )
                .await;
                issues += 1;
            }
            Err(e) => {
                insert_issue(
                    state,
                    playlist_id,
                    track.track_id,
                    "api_error",
                    &format!("{e}"),
                )
                .await;
                issues += 1;
            }
        }
        if index % 20 == 0 {
            events::emit(
                &state.db,
                job.id,
                Some(user_id),
                &job.kind,
                "running",
                Some("matching"),
                Some((index + 1) as f32 / tracks.len().max(1) as f32 * 100.0),
                &format!("matched {} track(s)", uris.len()),
                json!({"playlist_id": playlist_id}),
            )
            .await
            .ok();
        }
    }

    // Replace the remote playlist with the local order, 100 URIs per call.
    let mut snapshot_id = None;
    for (chunk_index, chunk) in uris.chunks(100).enumerate() {
        let body = json!({ "uris": chunk });
        let method = if chunk_index == 0 {
            Method::PUT
        } else {
            Method::POST
        };
        let url = format!("{}/playlists/{}/tracks", client::API_BASE, spotify_id);
        let (_, value) = client::request(state, &token, method, &url, Some(body))
            .await
            .map_err(|e| anyhow!("Spotify push failed: {e}"))?;
        if let Some(snapshot) = value.get("snapshot_id").and_then(|v| v.as_str()) {
            snapshot_id = Some(snapshot.to_string());
        }
    }

    sqlx::query(
        "UPDATE playlists SET last_synced_at = now(), updated_at = now(),
                              spotify_snapshot_id = COALESCE($2, spotify_snapshot_id)
         WHERE id = $1",
    )
    .bind(playlist_id)
    .bind(&snapshot_id)
    .execute(&state.db)
    .await?;

    Ok(json!({
        "status": "pushed",
        "playlist_id": playlist_id,
        "tracks": uris.len(),
        "issues": issues,
        "snapshot_id": snapshot_id,
    }))
}
