//! Playlist CRUD, ordering, entitlement upsert and fetch dispatch.

use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderMap};
use axum::response::IntoResponse;
use axum::routing::{delete, get, post, put};
use axum::{Json, Router};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use uuid::Uuid;

use crate::auth::extractors::AuthUser;
use crate::catalog::search;
use crate::error::{ApiResult, AppError};
use crate::jobs::kinds::JobKind;
use crate::jobs::queue;
use crate::playlists::{PlaylistDetail, PlaylistDto, PlaylistTrackDto};
use crate::state::AppState;

#[derive(sqlx::FromRow)]
struct PlaylistRow {
    id: Uuid,
    owner_user_id: Uuid,
    name: String,
    description: String,
    is_public: bool,
    source: String,
    spotify_playlist_id: Option<String>,
    sync_enabled: bool,
    last_synced_at: Option<DateTime<Utc>>,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
    track_count: i64,
    ready_count: i64,
}

impl PlaylistRow {
    fn dto(&self) -> PlaylistDto {
        PlaylistDto {
            id: self.id,
            name: self.name.clone(),
            description: self.description.clone(),
            is_public: self.is_public,
            source: self.source.clone(),
            spotify_playlist_id: self.spotify_playlist_id.clone(),
            sync_enabled: self.sync_enabled,
            track_count: self.track_count,
            ready_count: self.ready_count,
            last_synced_at: self.last_synced_at,
            created_at: self.created_at,
            updated_at: self.updated_at,
        }
    }
}

const PLAYLIST_SELECT: &str = r#"
SELECT p.id, p.owner_user_id, p.name, p.description, p.is_public, p.source,
       p.spotify_playlist_id, p.sync_enabled, p.last_synced_at, p.created_at, p.updated_at,
       (SELECT count(*) FROM playlist_tracks pt WHERE pt.playlist_id = p.id) AS track_count,
       (SELECT count(*) FROM playlist_tracks pt
          JOIN audio_files af ON af.track_id = pt.track_id
         WHERE pt.playlist_id = p.id AND af.status = 'ready' AND af.scope = 'library'
       ) AS ready_count
FROM playlists p
"#;

async fn load_playlist(state: &AppState, id: Uuid) -> Result<PlaylistRow, AppError> {
    sqlx::query_as::<_, PlaylistRow>(&format!("{PLAYLIST_SELECT} WHERE p.id = $1"))
        .bind(id)
        .fetch_optional(&state.db)
        .await?
        .ok_or_else(|| AppError::not_found("not_found", "Playlist not found"))
}

fn require_access(row: &PlaylistRow, user: &AuthUser) -> Result<(), AppError> {
    if row.owner_user_id == user.id || row.is_public || user.is_admin() {
        Ok(())
    } else {
        Err(AppError::not_found("not_found", "Playlist not found"))
    }
}

fn require_owner(row: &PlaylistRow, user: &AuthUser) -> Result<(), AppError> {
    if row.owner_user_id == user.id || user.is_admin() {
        Ok(())
    } else {
        Err(AppError::forbidden(
            "forbidden",
            "Only the owner can modify this playlist",
        ))
    }
}

#[derive(Debug, Deserialize)]
pub struct CreatePlaylist {
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub is_public: bool,
    #[serde(default)]
    pub source: Option<String>,
    #[serde(default)]
    pub spotify_playlist_id: Option<String>,
    #[serde(default)]
    pub sync_enabled: Option<bool>,
}

pub async fn create(
    State(state): State<AppState>,
    user: AuthUser,
    Json(body): Json<CreatePlaylist>,
) -> ApiResult<Json<serde_json::Value>> {
    let name = body.name.trim();
    if name.is_empty() || name.len() > 200 {
        return Err(AppError::validation("name must be 1-200 characters"));
    }
    let source = body.source.unwrap_or_else(|| {
        if body.spotify_playlist_id.is_some() {
            "spotify".into()
        } else {
            "local".into()
        }
    });
    if source != "local" && source != "spotify" {
        return Err(AppError::validation("source must be local or spotify"));
    }
    if source == "spotify" && body.spotify_playlist_id.is_none() {
        return Err(AppError::validation(
            "spotify_playlist_id is required for a Spotify playlist",
        ));
    }
    let id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO playlists
            (id, owner_user_id, name, description, is_public, source,
             spotify_playlist_id, sync_enabled)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
    )
    .bind(id)
    .bind(user.id)
    .bind(name)
    .bind(&body.description)
    .bind(body.is_public)
    .bind(&source)
    .bind(&body.spotify_playlist_id)
    .bind(body.sync_enabled.unwrap_or(true))
    .execute(&state.db)
    .await
    .map_err(|e| match e {
        sqlx::Error::Database(db) if db.is_unique_violation() => {
            AppError::conflict("conflict", "That Spotify playlist is already linked")
        }
        other => other.into(),
    })?;

    let mut job_id = None;
    if source == "spotify" {
        let job = queue::enqueue(
            &state.db,
            JobKind::ImportSpotifyPlaylist,
            Some(user.id),
            serde_json::json!({
                "playlist_id": id,
                "spotify_playlist_id": body.spotify_playlist_id,
            }),
            None,
        )
        .await?;
        job_id = Some(job.id);
    }
    Ok(Json(serde_json::json!({"id": id, "job_id": job_id})))
}

#[derive(Debug, Deserialize)]
pub struct ListQuery {
    pub limit: Option<i64>,
}

pub async fn list(
    State(state): State<AppState>,
    user: AuthUser,
    Query(query): Query<ListQuery>,
) -> ApiResult<Json<serde_json::Value>> {
    let limit = query.limit.unwrap_or(100).clamp(1, 200);
    let rows = sqlx::query_as::<_, PlaylistRow>(&format!(
        "{PLAYLIST_SELECT}
         WHERE p.owner_user_id = $1 OR p.is_public
         ORDER BY p.updated_at DESC LIMIT $2"
    ))
    .bind(user.id)
    .bind(limit)
    .fetch_all(&state.db)
    .await?;
    let items: Vec<PlaylistDto> = rows.iter().map(|r| r.dto()).collect();
    Ok(Json(
        serde_json::json!({"items": items, "next_cursor": null}),
    ))
}

pub async fn get_one(
    State(state): State<AppState>,
    user: AuthUser,
    Path(playlist_id): Path<Uuid>,
) -> ApiResult<Json<PlaylistDetail>> {
    let row = load_playlist(&state, playlist_id).await?;
    require_access(&row, &user)?;
    let etag = playlist_etag(&state.db, playlist_id).await?;
    Ok(Json(PlaylistDetail {
        playlist: row.dto(),
        etag,
    }))
}

pub async fn playlist_etag(db: &PgPool, playlist_id: Uuid) -> Result<String, AppError> {
    let ids: Vec<(Uuid, i64)> = sqlx::query_as(
        "SELECT track_id, position FROM playlist_tracks WHERE playlist_id = $1 ORDER BY position",
    )
    .bind(playlist_id)
    .fetch_all(db)
    .await?;
    let material = ids
        .iter()
        .map(|(id, pos)| format!("{id}:{pos}"))
        .collect::<Vec<_>>()
        .join("|");
    Ok(blake3::hash(material.as_bytes()).to_hex().to_string())
}

#[derive(Debug, Deserialize)]
pub struct PatchPlaylist {
    pub name: Option<String>,
    pub description: Option<String>,
    pub is_public: Option<bool>,
    pub sync_enabled: Option<bool>,
}

pub async fn patch_playlist(
    State(state): State<AppState>,
    user: AuthUser,
    Path(playlist_id): Path<Uuid>,
    Json(body): Json<PatchPlaylist>,
) -> ApiResult<Json<PlaylistDto>> {
    let row = load_playlist(&state, playlist_id).await?;
    require_owner(&row, &user)?;
    if let Some(name) = &body.name {
        if name.trim().is_empty() || name.len() > 200 {
            return Err(AppError::validation("name must be 1-200 characters"));
        }
    }
    sqlx::query(
        "UPDATE playlists SET
            name = COALESCE($2, name),
            description = COALESCE($3, description),
            is_public = COALESCE($4, is_public),
            sync_enabled = COALESCE($5, sync_enabled),
            updated_at = now()
         WHERE id = $1",
    )
    .bind(playlist_id)
    .bind(body.name.as_deref().map(str::trim))
    .bind(body.description.as_deref())
    .bind(body.is_public)
    .bind(body.sync_enabled)
    .execute(&state.db)
    .await?;
    Ok(Json(load_playlist(&state, playlist_id).await?.dto()))
}

pub async fn delete_playlist(
    State(state): State<AppState>,
    user: AuthUser,
    Path(playlist_id): Path<Uuid>,
) -> ApiResult<Json<serde_json::Value>> {
    let row = load_playlist(&state, playlist_id).await?;
    require_owner(&row, &user)?;
    sqlx::query("DELETE FROM playlists WHERE id = $1")
        .bind(playlist_id)
        .execute(&state.db)
        .await?;
    Ok(Json(serde_json::json!({"deleted": true})))
}

#[derive(sqlx::FromRow)]
struct PlaylistTrackRow {
    track_id: Uuid,
    position: i64,
    added_at: DateTime<Utc>,
    spotify_uri: Option<String>,
    removed_on_spotify_at: Option<DateTime<Utc>>,
}

pub async fn list_tracks(
    State(state): State<AppState>,
    user: AuthUser,
    Path(playlist_id): Path<Uuid>,
) -> ApiResult<Json<serde_json::Value>> {
    let row = load_playlist(&state, playlist_id).await?;
    require_access(&row, &user)?;
    let ids = sqlx::query_as::<_, PlaylistTrackRow>(
        "SELECT track_id, position, added_at, spotify_uri, removed_on_spotify_at
             FROM playlist_tracks WHERE playlist_id = $1 ORDER BY position",
    )
    .bind(playlist_id)
    .fetch_all(&state.db)
    .await?;
    let track_ids: Vec<Uuid> = ids.iter().map(|row| row.track_id).collect();
    let tracks = search::get_tracks_by_ids(&state, user.id, &track_ids).await?;
    let mut items = Vec::new();
    for row in ids {
        if let Some(track) = tracks.get(&row.track_id).cloned() {
            items.push(PlaylistTrackDto {
                id: row.track_id,
                position: row.position,
                added_at: row.added_at,
                spotify_uri: row.spotify_uri,
                removed_on_spotify_at: row.removed_on_spotify_at,
                track,
            });
        }
    }
    let etag = playlist_etag(&state.db, playlist_id).await?;
    Ok(Json(serde_json::json!({"items": items, "etag": etag})))
}

#[derive(Debug, Deserialize)]
pub struct AddTracks {
    #[serde(default)]
    pub track_id: Option<Uuid>,
    #[serde(default)]
    pub track_ids: Option<Vec<Uuid>>,
}

#[derive(Debug, Serialize)]
pub struct AddTracksResult {
    pub added: Vec<Uuid>,
    pub skipped: Vec<Uuid>,
    pub job_ids: Vec<Uuid>,
}

pub async fn add_tracks(
    State(state): State<AppState>,
    user: AuthUser,
    Path(playlist_id): Path<Uuid>,
    Json(body): Json<AddTracks>,
) -> ApiResult<Json<AddTracksResult>> {
    let playlist = load_playlist(&state, playlist_id).await?;
    require_owner(&playlist, &user)?;

    let mut requested: Vec<Uuid> = body.track_ids.unwrap_or_default();
    if let Some(single) = body.track_id {
        requested.push(single);
    }
    let mut seen = std::collections::HashSet::new();
    let wanted: Vec<Uuid> = requested
        .into_iter()
        .filter(|track_id| seen.insert(*track_id))
        .collect();
    if wanted.is_empty() {
        return Err(AppError::validation("track_id or track_ids is required"));
    }
    if wanted.len() > 500 {
        return Err(AppError::validation("at most 500 tracks per request"));
    }

    let mut added = Vec::new();
    let mut skipped = Vec::new();
    let mut job_ids = Vec::new();

    let mut tx = state.db.begin().await?;
    // Serialize concurrent adds on this playlist so two requests cannot pick
    // the same base position and interleave tracks.
    sqlx::query("SELECT 1 FROM playlists WHERE id = $1 FOR UPDATE")
        .bind(playlist_id)
        .execute(&mut *tx)
        .await?;
    let mut position: i64 = sqlx::query_scalar(
        "SELECT COALESCE(max(position), 0) FROM playlist_tracks WHERE playlist_id = $1",
    )
    .bind(playlist_id)
    .fetch_one(&mut *tx)
    .await?;

    for track_id in &wanted {
        let exists: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM tracks WHERE id = $1)")
            .bind(track_id)
            .fetch_one(&mut *tx)
            .await?;
        if !exists {
            skipped.push(*track_id);
            continue;
        }
        position += 1000;
        let inserted = sqlx::query(
            "INSERT INTO playlist_tracks (id, playlist_id, track_id, position, added_by_user_id)
             VALUES ($1, $2, $3, $4, $5)
             ON CONFLICT (playlist_id, track_id) DO NOTHING",
        )
        .bind(Uuid::now_v7())
        .bind(playlist_id)
        .bind(track_id)
        .bind(position)
        .bind(user.id)
        .execute(&mut *tx)
        .await?
        .rows_affected();
        if inserted == 0 {
            skipped.push(*track_id);
            continue;
        }
        added.push(*track_id);

        // Entitlement in the same transaction as the playlist add.
        sqlx::query(
            "INSERT INTO user_library (user_id, track_id, added_via, source_playlist_id)
             VALUES ($1, $2, 'playlist', $3)
             ON CONFLICT (user_id, track_id)
             DO UPDATE SET updated_at = now(), source_playlist_id = COALESCE(user_library.source_playlist_id, EXCLUDED.source_playlist_id)",
        )
        .bind(user.id)
        .bind(track_id)
        .bind(playlist_id)
        .execute(&mut *tx)
        .await?;

        // Promote an active preview instead of re-downloading.
        let preview_id: Option<Uuid> = sqlx::query_scalar(
            "SELECT id FROM previews
             WHERE user_id = $1 AND track_id = $2 AND promoted_at IS NULL AND expires_at > now()
             LIMIT 1",
        )
        .bind(user.id)
        .bind(track_id)
        .fetch_optional(&mut *tx)
        .await?;
        if let Some(preview_id) = preview_id {
            sqlx::query("UPDATE previews SET promoted_at = now() WHERE id = $1")
                .bind(preview_id)
                .execute(&mut *tx)
                .await?;
            let job = queue::enqueue_tx(
                &mut tx,
                JobKind::PromotePreview,
                Some(user.id),
                serde_json::json!({"preview_id": preview_id, "track_id": track_id, "playlist_id": playlist_id}),
                None,
            )
            .await?;
            job_ids.push(job);
        } else {
            let ready: bool = sqlx::query_scalar(
                "SELECT EXISTS (SELECT 1 FROM audio_files
                  WHERE track_id = $1 AND status = 'ready' AND scope = 'library')",
            )
            .bind(track_id)
            .fetch_one(&mut *tx)
            .await?;
            if !ready {
                // Reuse an existing fetch job instead of downloading twice,
                // and attach the playlist so its SSE stream sees progress.
                let existing: Option<Uuid> = sqlx::query_scalar(
                    "SELECT id FROM jobs
                     WHERE kind = 'fetch_audio' AND status IN ('queued', 'running')
                       AND payload->>'track_id' = $1
                     ORDER BY created_at LIMIT 1",
                )
                .bind(track_id.to_string())
                .fetch_optional(&mut *tx)
                .await?;
                let job =
                    match existing {
                        Some(id) => {
                            sqlx::query(
                                "UPDATE jobs
                             SET payload = payload || jsonb_build_object('playlist_id', $2)
                             WHERE id = $1",
                            )
                            .bind(id)
                            .bind(playlist_id)
                            .execute(&mut *tx)
                            .await?;
                            id
                        }
                        None => queue::enqueue_tx(
                            &mut tx,
                            JobKind::FetchAudio,
                            Some(user.id),
                            serde_json::json!({"track_id": track_id, "playlist_id": playlist_id}),
                            None,
                        )
                        .await?,
                    };
                job_ids.push(job);
            }
        }
    }

    if playlist.spotify_playlist_id.is_some() && playlist.sync_enabled && !added.is_empty() {
        let job = queue::enqueue_tx(
            &mut tx,
            JobKind::PushSpotifyPlaylist,
            Some(user.id),
            serde_json::json!({"playlist_id": playlist_id}),
            None,
        )
        .await?;
        job_ids.push(job);
    }

    if !added.is_empty() {
        sqlx::query("UPDATE playlists SET updated_at = now() WHERE id = $1")
            .bind(playlist_id)
            .execute(&mut *tx)
            .await?;
    }

    tx.commit().await?;
    Ok(Json(AddTracksResult {
        added,
        skipped,
        job_ids,
    }))
}

pub async fn remove_track(
    State(state): State<AppState>,
    user: AuthUser,
    Path((playlist_id, track_id)): Path<(Uuid, Uuid)>,
) -> ApiResult<Json<serde_json::Value>> {
    let playlist = load_playlist(&state, playlist_id).await?;
    require_owner(&playlist, &user)?;
    let mut tx = state.db.begin().await?;
    let affected =
        sqlx::query("DELETE FROM playlist_tracks WHERE playlist_id = $1 AND track_id = $2")
            .bind(playlist_id)
            .bind(track_id)
            .execute(&mut *tx)
            .await?
            .rows_affected();
    let mut job_id = None;
    if affected > 0 && playlist.spotify_playlist_id.is_some() && playlist.sync_enabled {
        job_id = Some(
            queue::enqueue_tx(
                &mut tx,
                JobKind::PushSpotifyPlaylist,
                Some(user.id),
                serde_json::json!({"playlist_id": playlist_id}),
                None,
            )
            .await?,
        );
    }
    if affected > 0 {
        sqlx::query("UPDATE playlists SET updated_at = now() WHERE id = $1")
            .bind(playlist_id)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    Ok(Json(
        serde_json::json!({"removed": affected > 0, "job_id": job_id}),
    ))
}

#[derive(Debug, Deserialize)]
pub struct ReorderRequest {
    pub track_ids: Vec<Uuid>,
}

pub async fn reorder(
    State(state): State<AppState>,
    user: AuthUser,
    Path(playlist_id): Path<Uuid>,
    headers: HeaderMap,
    Json(body): Json<ReorderRequest>,
) -> ApiResult<Json<serde_json::Value>> {
    let playlist = load_playlist(&state, playlist_id).await?;
    require_owner(&playlist, &user)?;

    let mut tx = state.db.begin().await?;
    // Lock and validate against the same snapshot we are about to write, so
    // an add or remove between the check and the updates cannot slip in.
    sqlx::query("SELECT 1 FROM playlists WHERE id = $1 FOR UPDATE")
        .bind(playlist_id)
        .execute(&mut *tx)
        .await?;
    if let Some(if_match) = headers.get(header::IF_MATCH).and_then(|v| v.to_str().ok()) {
        let current = playlist_etag(&state.db, playlist_id).await?;
        let provided = if_match.trim_matches('"');
        if provided != current {
            return Err(AppError::conflict(
                "conflict",
                "The playlist changed; reload and try again",
            ));
        }
    }

    let current_ids: Vec<Uuid> = sqlx::query_scalar(
        "SELECT track_id FROM playlist_tracks WHERE playlist_id = $1 ORDER BY position",
    )
    .bind(playlist_id)
    .fetch_all(&mut *tx)
    .await?;
    let mut sorted = body.track_ids.clone();
    sorted.sort();
    let mut current_sorted = current_ids.clone();
    current_sorted.sort();
    if sorted != current_sorted {
        return Err(AppError::validation(
            "track_ids must contain exactly the playlist's tracks",
        ));
    }

    for (index, track_id) in body.track_ids.iter().enumerate() {
        sqlx::query(
            "UPDATE playlist_tracks SET position = $3
             WHERE playlist_id = $1 AND track_id = $2",
        )
        .bind(playlist_id)
        .bind(track_id)
        .bind((index as i64 + 1) * 1000)
        .execute(&mut *tx)
        .await?;
    }
    sqlx::query("UPDATE playlists SET updated_at = now() WHERE id = $1")
        .bind(playlist_id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    let etag = playlist_etag(&state.db, playlist_id).await?;
    Ok(Json(serde_json::json!({"ok": true, "etag": etag})))
}

#[derive(Debug, Serialize)]
pub struct FetchPlaylistResult {
    pub jobs: Vec<Uuid>,
    pub status: &'static str,
    /// A Spotify pull was queued because the playlist is linked and syncing.
    pub syncing: bool,
    /// Tracks in the local playlist that still have no ready audio.
    pub missing: usize,
}

pub async fn fetch_playlist(
    State(state): State<AppState>,
    user: AuthUser,
    Path(playlist_id): Path<Uuid>,
) -> ApiResult<Json<FetchPlaylistResult>> {
    let playlist = load_playlist(&state, playlist_id).await?;
    require_owner(&playlist, &user)?;
    let missing: Vec<Uuid> = sqlx::query_scalar(
        r#"
        SELECT pt.track_id FROM playlist_tracks pt
        WHERE pt.playlist_id = $1
          AND NOT EXISTS (
              SELECT 1 FROM audio_files af
              WHERE af.track_id = pt.track_id AND af.status = 'ready' AND af.scope = 'library'
          )
        ORDER BY pt.position
        "#,
    )
    .bind(playlist_id)
    .fetch_all(&state.db)
    .await?;
    let missing_count = missing.len();
    let mut job_ids = Vec::new();

    // A Spotify-linked playlist can have new songs that are not local yet.
    // Pull those before (or alongside) fetching missing audio so the button
    // always checks the source of truth instead of only the local copy.
    let syncing = playlist.spotify_playlist_id.is_some() && playlist.sync_enabled;
    if syncing {
        let existing: Option<Uuid> = sqlx::query_scalar(
            "SELECT id FROM jobs
             WHERE kind = $2 AND status IN ('queued', 'running')
               AND payload->>'playlist_id' = $1
             ORDER BY created_at LIMIT 1",
        )
        .bind(playlist_id.to_string())
        .bind(JobKind::SyncSpotifyPlaylist.as_str())
        .fetch_optional(&state.db)
        .await?;
        let job_id = match existing {
            Some(id) => id,
            None => {
                queue::enqueue(
                    &state.db,
                    JobKind::SyncSpotifyPlaylist,
                    Some(user.id),
                    serde_json::json!({"playlist_id": playlist_id}),
                    None,
                )
                .await?
                .id
            }
        };
        job_ids.push(job_id);
    }

    for track_id in missing {
        if let Some(job) =
            queue::enqueue_fetch_audio_once(&state.db, Some(user.id), track_id).await?
        {
            job_ids.push(job);
        }
    }
    Ok(Json(FetchPlaylistResult {
        jobs: job_ids,
        status: "queued",
        syncing,
        missing: missing_count,
    }))
}

#[derive(Debug, Serialize)]
pub struct JobAccepted {
    pub jobs: Vec<Uuid>,
    pub status: &'static str,
}

pub async fn recheck_playlist(
    State(state): State<AppState>,
    user: AuthUser,
    Path(playlist_id): Path<Uuid>,
) -> ApiResult<Json<JobAccepted>> {
    let playlist = load_playlist(&state, playlist_id).await?;
    require_owner(&playlist, &user)?;
    let tracks: Vec<Uuid> = sqlx::query_scalar(
        r#"
        SELECT DISTINCT pt.track_id FROM playlist_tracks pt
        JOIN audio_files af ON af.track_id = pt.track_id
        WHERE pt.playlist_id = $1 AND af.status = 'ready' AND af.scope = 'library'
          AND af.provenance <> 'lossless'
        "#,
    )
    .bind(playlist_id)
    .fetch_all(&state.db)
    .await?;
    let mut job_ids = Vec::new();
    for track_id in tracks {
        let job = queue::enqueue(
            &state.db,
            JobKind::FetchAudio,
            Some(user.id),
            serde_json::json!({"track_id": track_id, "playlist_id": playlist_id, "force": true, "recheck": true}),
            Some(200),
        )
        .await?;
        job_ids.push(job.id);
    }
    Ok(Json(JobAccepted {
        jobs: job_ids,
        status: "queued",
    }))
}

pub async fn sync_playlist(
    State(state): State<AppState>,
    user: AuthUser,
    Path(playlist_id): Path<Uuid>,
) -> ApiResult<Json<JobAccepted>> {
    let playlist = load_playlist(&state, playlist_id).await?;
    require_owner(&playlist, &user)?;
    if playlist.spotify_playlist_id.is_none() {
        return Err(AppError::validation("playlist is not linked to Spotify"));
    }
    let job = queue::enqueue(
        &state.db,
        JobKind::SyncSpotifyPlaylist,
        Some(user.id),
        serde_json::json!({"playlist_id": playlist_id}),
        None,
    )
    .await?;
    Ok(Json(JobAccepted {
        jobs: vec![job.id],
        status: "queued",
    }))
}

pub async fn push_playlist(
    State(state): State<AppState>,
    user: AuthUser,
    Path(playlist_id): Path<Uuid>,
) -> ApiResult<Json<JobAccepted>> {
    let playlist = load_playlist(&state, playlist_id).await?;
    require_owner(&playlist, &user)?;
    if playlist.spotify_playlist_id.is_none() {
        return Err(AppError::validation("playlist is not linked to Spotify"));
    }
    let job = queue::enqueue(
        &state.db,
        JobKind::PushSpotifyPlaylist,
        Some(user.id),
        serde_json::json!({"playlist_id": playlist_id}),
        None,
    )
    .await?;
    Ok(Json(JobAccepted {
        jobs: vec![job.id],
        status: "queued",
    }))
}

pub async fn list_sync_issues(
    State(state): State<AppState>,
    user: AuthUser,
    Path(playlist_id): Path<Uuid>,
) -> ApiResult<Json<serde_json::Value>> {
    let playlist = load_playlist(&state, playlist_id).await?;
    require_access(&playlist, &user)?;
    let rows = sqlx::query_as::<_, (Uuid, Option<Uuid>, String, String, DateTime<Utc>)>(
        "SELECT id, track_id, kind, message, created_at FROM spotify_sync_issues
         WHERE playlist_id = $1 AND resolved_at IS NULL ORDER BY created_at DESC",
    )
    .bind(playlist_id)
    .fetch_all(&state.db)
    .await?;
    let items: Vec<serde_json::Value> = rows
        .into_iter()
        .map(|(id, track_id, kind, message, created_at)| {
            serde_json::json!({
                "id": id, "track_id": track_id, "kind": kind,
                "message": message, "created_at": created_at
            })
        })
        .collect();
    Ok(Json(serde_json::json!({"items": items})))
}

pub async fn retry_sync_issue(
    State(state): State<AppState>,
    user: AuthUser,
    Path((playlist_id, issue_id)): Path<(Uuid, Uuid)>,
) -> ApiResult<Json<JobAccepted>> {
    let playlist = load_playlist(&state, playlist_id).await?;
    require_owner(&playlist, &user)?;
    sqlx::query(
        "UPDATE spotify_sync_issues SET resolved_at = now()
         WHERE id = $1 AND playlist_id = $2",
    )
    .bind(issue_id)
    .bind(playlist_id)
    .execute(&state.db)
    .await?;
    let job = queue::enqueue(
        &state.db,
        JobKind::PushSpotifyPlaylist,
        Some(user.id),
        serde_json::json!({"playlist_id": playlist_id}),
        None,
    )
    .await?;
    Ok(Json(JobAccepted {
        jobs: vec![job.id],
        status: "queued",
    }))
}

pub async fn playlist_events(
    State(state): State<AppState>,
    user: AuthUser,
    Path(playlist_id): Path<Uuid>,
    headers: HeaderMap,
) -> ApiResult<axum::response::Response> {
    let playlist = load_playlist(&state, playlist_id).await?;
    require_access(&playlist, &user)?;
    let last_id = headers
        .get("last-event-id")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse::<i64>().ok())
        .unwrap_or(0);
    crate::jobs::sse::playlist_stream(state, playlist_id, last_id)
        .await
        .map(IntoResponse::into_response)
}

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/playlists", get(list).post(create))
        .route(
            "/playlists/{playlist_id}",
            get(get_one).patch(patch_playlist).delete(delete_playlist),
        )
        .route(
            "/playlists/{playlist_id}/tracks",
            get(list_tracks).post(add_tracks),
        )
        .route(
            "/playlists/{playlist_id}/tracks/{track_id}",
            delete(remove_track),
        )
        .route("/playlists/{playlist_id}/tracks/order", put(reorder))
        .route("/playlists/{playlist_id}/fetch", post(fetch_playlist))
        .route(
            "/playlists/{playlist_id}/recheck-lossless",
            post(recheck_playlist),
        )
        .route("/playlists/{playlist_id}/sync", post(sync_playlist))
        .route("/playlists/{playlist_id}/sync/spotify", post(push_playlist))
        .route(
            "/playlists/{playlist_id}/sync-issues",
            get(list_sync_issues),
        )
        .route(
            "/playlists/{playlist_id}/sync-issues/{issue_id}/retry",
            post(retry_sync_issue),
        )
        .route("/playlists/{playlist_id}/events", get(playlist_events))
}
