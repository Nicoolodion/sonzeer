//! Import a Spotify playlist and pull subsequent changes.

use anyhow::{anyhow, Result};
use serde_json::{json, Value};
use uuid::Uuid;

use crate::acquisition::identity::{DeezerOracle, Track as CanonicalTrack};
use crate::catalog::covers;
use crate::catalog::match_or_create;
use crate::jobs::events;
use crate::jobs::queue::{self, JobRow};
use crate::spotify::client;
use crate::state::AppState;

async fn playlist_meta(state: &AppState, token: &str, spotify_id: &str) -> Value {
    client::get_json(
        state,
        token,
        &format!("{}/playlists/{spotify_id}", client::API_BASE),
    )
    .await
    .unwrap_or(Value::Null)
}

const ITEMS_PAGE_SIZE: i64 = 50;

async fn fetch_all_items(
    state: &AppState,
    token: &str,
    spotify_id: &str,
) -> Result<Vec<Value>, crate::error::AppError> {
    let mut items = Vec::new();
    let mut offset = 0i64;
    loop {
        let url = format!(
            "{}/playlists/{spotify_id}/items?limit={ITEMS_PAGE_SIZE}&offset={offset}&additional_types=track",
            client::API_BASE
        );
        let value = client::get_json(state, token, &url).await?;
        let batch = crate::spotify::oauth::simplify_items(&value);
        let total = value.get("total").and_then(|v| v.as_i64()).unwrap_or(0);
        let page_len = value
            .get("items")
            .and_then(|v| v.as_array())
            .map(|items| items.len())
            .unwrap_or(0);
        items.extend(batch);
        offset += page_len as i64;
        if page_len < ITEMS_PAGE_SIZE as usize || offset >= total {
            break;
        }
    }
    Ok(items)
}

async fn insert_issue(
    state: &AppState,
    playlist_id: Uuid,
    track_id: Option<Uuid>,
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

async fn canonical_for_item(
    state: &AppState,
    oracle: &DeezerOracle,
    item: &Value,
) -> Option<CanonicalTrack> {
    let title = item.get("title").and_then(|v| v.as_str()).unwrap_or("");
    let artists: Vec<String> = item
        .get("artists")
        .and_then(|v| v.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|x| x.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    let artist = artists.first().cloned().unwrap_or_default();
    if title.is_empty() {
        return None;
    }
    let duration_ms = item
        .get("duration_ms")
        .and_then(|v| v.as_i64())
        .unwrap_or(0);
    let duration = duration_ms as f64 / 1000.0;
    let isrc = item
        .get("isrc")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();

    if !isrc.is_empty() {
        if let Ok(Some(found)) = oracle.by_isrc(&state.http, &isrc).await {
            return Some(found);
        }
    }
    if !artist.is_empty() {
        let candidates = oracle.search(&state.http, title, &artist, 8).await;
        let close = candidates
            .into_iter()
            .filter(|c| c.duration > 0.0 && (c.duration - duration).abs() <= 6.0)
            .min_by(|a, b| {
                (a.duration - duration)
                    .abs()
                    .partial_cmp(&(b.duration - duration).abs())
                    .unwrap_or(std::cmp::Ordering::Equal)
            });
        if let Some(mut best) = close {
            if best.isrc.is_empty() {
                best.isrc = isrc.clone();
            }
            return Some(best);
        }
    }

    // Keep the real Spotify identity rather than filing a different song.
    Some(CanonicalTrack {
        title: title.to_string(),
        artist,
        album: item
            .get("album")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string(),
        duration,
        isrc,
        year: item
            .get("album_release_date")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .chars()
            .take(4)
            .collect(),
        source: "spotify".into(),
        cover: item
            .get("cover")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string(),
        ..Default::default()
    })
}

async fn upsert_playlist_track(
    state: &AppState,
    playlist_id: Uuid,
    user_id: Uuid,
    track_id: Uuid,
    spotify_uri: Option<&str>,
) -> Result<bool> {
    let next = crate::playlists::sync::next_position(&state.db, playlist_id).await?;
    let inserted = sqlx::query(
        "INSERT INTO playlist_tracks
            (id, playlist_id, track_id, position, added_by_user_id, spotify_uri)
         VALUES ($1, $2, $3, $4, $5, $6)
         ON CONFLICT (playlist_id, track_id) DO UPDATE SET
             removed_on_spotify_at = NULL,
             spotify_uri = COALESCE(playlist_tracks.spotify_uri, EXCLUDED.spotify_uri)",
    )
    .bind(Uuid::now_v7())
    .bind(playlist_id)
    .bind(track_id)
    .bind(next)
    .bind(user_id)
    .bind(spotify_uri)
    .execute(&state.db)
    .await?
    .rows_affected();
    sqlx::query(
        "INSERT INTO user_library (user_id, track_id, added_via, source_playlist_id)
         VALUES ($1, $2, 'spotify_import', $3)
         ON CONFLICT (user_id, track_id) DO UPDATE SET updated_at = now()",
    )
    .bind(user_id)
    .bind(track_id)
    .bind(playlist_id)
    .execute(&state.db)
    .await?;
    Ok(inserted > 0)
}

struct ImportContext<'a> {
    state: &'a AppState,
    playlist_id: Uuid,
    user_id: Uuid,
    job: &'a JobRow,
    oracle: DeezerOracle,
}

async fn import_items(
    ctx: &ImportContext<'_>,
    items: &[Value],
    mark_removed: bool,
) -> Result<Value> {
    let mut imported = 0u64;
    let mut skipped = 0u64;
    let mut issues = 0u64;
    let mut seen_tracks = Vec::new();

    for (index, item) in items.iter().enumerate() {
        if index % 25 == 0
            && queue::is_cancelled(&ctx.state.db, ctx.job.id)
                .await
                .unwrap_or(false)
        {
            return Err(anyhow!("cancelled"));
        }
        if item.get("unavailable").and_then(|v| v.as_bool()) == Some(true) {
            let kind = item
                .get("kind")
                .and_then(|v| v.as_str())
                .unwrap_or("unavailable");
            insert_issue(
                ctx.state,
                ctx.playlist_id,
                None,
                kind,
                "item cannot be imported",
            )
            .await;
            issues += 1;
            skipped += 1;
            continue;
        }
        let Some(canonical) = canonical_for_item(ctx.state, &ctx.oracle, item).await else {
            insert_issue(
                ctx.state,
                ctx.playlist_id,
                None,
                "track_not_found",
                "no metadata for item",
            )
            .await;
            issues += 1;
            skipped += 1;
            continue;
        };
        let track_id = match match_or_create(&ctx.state.db, &canonical).await {
            Ok(id) => id,
            Err(e) => {
                tracing::warn!(error = %e, "match_or_create failed during import");
                issues += 1;
                skipped += 1;
                continue;
            }
        };
        seen_tracks.push(track_id);

        // Attach artwork while the playlist is being imported. The cover is
        // also used by the playlist tile, so fetch it before the card first
        // renders instead of waiting for a lazy lookup.
        if !canonical.cover.is_empty() {
            let _ = tokio::time::timeout(
                std::time::Duration::from_secs(8),
                covers::ensure_track_cover(ctx.state, track_id, Some(&canonical.cover)),
            )
            .await;
        }

        if let Some(spotify_id) = item.get("spotify_id").and_then(|v| v.as_str()) {
            let _ = sqlx::query(
                "UPDATE tracks SET spotify_id = COALESCE(spotify_id, $2) WHERE id = $1",
            )
            .bind(track_id)
            .bind(spotify_id)
            .execute(&ctx.state.db)
            .await;
        }

        let uri = item.get("uri").and_then(|v| v.as_str());
        match upsert_playlist_track(ctx.state, ctx.playlist_id, ctx.user_id, track_id, uri).await {
            Ok(true) => imported += 1,
            Ok(false) => skipped += 1,
            Err(e) => {
                tracing::warn!(error = %e, "cannot add imported track");
                skipped += 1;
            }
        }

        // Fetch audio early so downloads overlap the metadata import.
        let ready: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM audio_files
              WHERE track_id = $1 AND status = 'ready' AND scope = 'library')",
        )
        .bind(track_id)
        .fetch_one(&ctx.state.db)
        .await?;
        if !ready {
            let _ =
                queue::enqueue_fetch_audio_once(&ctx.state.db, Some(ctx.user_id), track_id).await;
        }

        if index % 50 == 0 {
            events::emit(
                &ctx.state.db,
                ctx.job.id,
                Some(ctx.user_id),
                &ctx.job.kind,
                "running",
                Some("importing"),
                Some((index + 1) as f32 / items.len().max(1) as f32 * 100.0),
                &format!("imported {imported} track(s)"),
                json!({"playlist_id": ctx.playlist_id, "track_id": track_id}),
            )
            .await
            .ok();
        }
    }

    if mark_removed && !seen_tracks.is_empty() {
        sqlx::query(
            "UPDATE playlist_tracks SET removed_on_spotify_at = now()
             WHERE playlist_id = $1 AND track_id <> ALL($2)
               AND removed_on_spotify_at IS NULL",
        )
        .bind(ctx.playlist_id)
        .bind(&seen_tracks)
        .execute(&ctx.state.db)
        .await?;
    }

    Ok(json!({
        "imported": imported,
        "skipped": skipped,
        "issues": issues,
        "total_items": items.len(),
    }))
}

async fn session_for_job(
    state: &AppState,
    job: &JobRow,
) -> Result<(Uuid, Uuid, String), anyhow::Error> {
    let user_id = job
        .user_id
        .ok_or_else(|| anyhow!("spotify job requires a user"))?;
    let playlist_id: Uuid = job
        .payload
        .get("playlist_id")
        .and_then(|v| v.as_str())
        .and_then(|s| Uuid::parse_str(s).ok())
        .ok_or_else(|| anyhow!("spotify job requires a playlist_id"))?;
    let (_, token) = client::ensure_session(state, user_id)
        .await
        .map_err(|e| anyhow!("Spotify session unavailable: {e}"))?;
    Ok((user_id, playlist_id, token))
}

async fn spotify_playlist_id_of(
    state: &AppState,
    playlist_id: Uuid,
) -> Result<String, anyhow::Error> {
    sqlx::query_scalar::<_, Option<String>>(
        "SELECT spotify_playlist_id FROM playlists WHERE id = $1",
    )
    .bind(playlist_id)
    .fetch_optional(&state.db)
    .await?
    .flatten()
    .ok_or_else(|| anyhow!("playlist is not linked to Spotify"))
}

pub async fn run_import(state: &AppState, job: &JobRow) -> Result<Value> {
    let (user_id, playlist_id, token) = session_for_job(state, job).await?;
    let spotify_id = match job
        .payload
        .get("spotify_playlist_id")
        .and_then(|v| v.as_str())
        .map(str::to_string)
    {
        Some(id) => id,
        None => spotify_playlist_id_of(state, playlist_id).await?,
    };

    events::emit(
        &state.db,
        job.id,
        Some(user_id),
        &job.kind,
        "running",
        Some("fetching"),
        Some(0.0),
        "fetching playlist items from Spotify",
        json!({"playlist_id": playlist_id}),
    )
    .await?;

    let items = fetch_all_items(state, &token, &spotify_id).await?;
    let meta = playlist_meta(state, &token, &spotify_id).await;
    if let Some(name) = meta.get("name").and_then(|v| v.as_str()) {
        sqlx::query("UPDATE playlists SET name = $2 WHERE id = $1 AND source = 'spotify'")
            .bind(playlist_id)
            .bind(name)
            .execute(&state.db)
            .await?;
    }
    if let Some(snapshot) = meta.get("snapshot_id").and_then(|v| v.as_str()) {
        sqlx::query("UPDATE playlists SET spotify_snapshot_id = $2 WHERE id = $1")
            .bind(playlist_id)
            .bind(snapshot)
            .execute(&state.db)
            .await?;
    }

    let oracle = DeezerOracle::new(&state.cfg.deezer_base, &state.cfg.http_contact);
    let ctx = ImportContext {
        state,
        playlist_id,
        user_id,
        job,
        oracle,
    };
    let result = import_items(&ctx, &items, false).await?;

    sqlx::query("UPDATE playlists SET last_synced_at = now(), updated_at = now() WHERE id = $1")
        .bind(playlist_id)
        .execute(&state.db)
        .await?;

    let mut out = result;
    if let Some(obj) = out.as_object_mut() {
        obj.insert("status".into(), json!("imported"));
        obj.insert("playlist_id".into(), json!(playlist_id));
    }
    Ok(out)
}

pub async fn run_sync(state: &AppState, job: &JobRow) -> Result<Value> {
    let (user_id, playlist_id, token) = session_for_job(state, job).await?;
    let spotify_id = spotify_playlist_id_of(state, playlist_id).await?;
    events::emit(
        &state.db,
        job.id,
        Some(user_id),
        &job.kind,
        "running",
        Some("fetching"),
        Some(0.0),
        "pulling playlist changes from Spotify",
        json!({"playlist_id": playlist_id}),
    )
    .await?;
    let items = fetch_all_items(state, &token, &spotify_id).await?;
    let meta = playlist_meta(state, &token, &spotify_id).await;

    let oracle = DeezerOracle::new(&state.cfg.deezer_base, &state.cfg.http_contact);
    let ctx = ImportContext {
        state,
        playlist_id,
        user_id,
        job,
        oracle,
    };
    let result = import_items(&ctx, &items, true).await?;

    sqlx::query(
        "UPDATE playlists SET last_synced_at = now(), updated_at = now(),
                              spotify_snapshot_id = COALESCE($2, spotify_snapshot_id)
         WHERE id = $1",
    )
    .bind(playlist_id)
    .bind(meta.get("snapshot_id").and_then(|v| v.as_str()))
    .execute(&state.db)
    .await?;

    let mut out = result;
    if let Some(obj) = out.as_object_mut() {
        obj.insert("status".into(), json!("synced"));
        obj.insert("playlist_id".into(), json!(playlist_id));
    }
    Ok(out)
}
