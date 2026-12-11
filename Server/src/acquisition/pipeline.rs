//! Acquisition orchestrator: identity → Soulseek → free tier → lossy →
//! verification → normalization → tagging → staging/promote → DB row.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Result};
use serde_json::{json, Value};
use sqlx::PgPool;
use tokio::task::JoinSet;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::acquisition::identity::Track;
use crate::acquisition::providers::free_sources::{InternetArchive, Jamendo};
use crate::acquisition::providers::soulseek::{
    find_downloaded, locate_existing, snapshot, DownloadProgress, SearchProgress, SoulseekClient,
};
use crate::acquisition::providers::soulseek_pool::SoulseekPool;
use crate::acquisition::providers::ytdlp::YtDlp;
use crate::acquisition::providers::ProviderResult;
use crate::acquisition::scoring::{collect, Candidate};
use crate::acquisition::verify;
use crate::jobs::events;
use crate::jobs::queue::{self, JobRow};
use crate::state::AppState;
use crate::storage::paths;

const MAX_PARALLEL_PEERS: usize = 3;

#[derive(Clone)]
struct Reporter {
    db: PgPool,
    job_id: Uuid,
    user_id: Option<Uuid>,
    kind: String,
    track_id: Option<Uuid>,
    playlist_id: Option<Uuid>,
    last_progress: Arc<AtomicI64>,
}

impl Reporter {
    fn new(db: PgPool, job: &JobRow, track_id: Option<Uuid>) -> Self {
        Self {
            db,
            job_id: job.id,
            user_id: job.user_id,
            kind: job.kind.clone(),
            track_id,
            playlist_id: job
                .payload
                .get("playlist_id")
                .and_then(|v| v.as_str())
                .and_then(|s| Uuid::parse_str(s).ok()),
            last_progress: Arc::new(AtomicI64::new(0)),
        }
    }

    async fn state(&self, state: &str, phase: &str, message: &str) {
        let data = json!({
            "track_id": self.track_id,
            "playlist_id": self.playlist_id,
            "phase": phase,
        });
        if let Err(e) = events::emit(
            &self.db,
            self.job_id,
            self.user_id,
            &self.kind,
            state,
            Some(phase),
            None,
            message,
            data,
        )
        .await
        {
            tracing::warn!(error = %e, "job event insert failed");
        }
    }

    fn progress(&self, phase: &str, pct: f64, message: String) {
        let now = chrono::Utc::now().timestamp_millis();
        let last = self.last_progress.load(Ordering::Relaxed);
        if now - last < 700 {
            return;
        }
        self.last_progress.store(now, Ordering::Relaxed);
        let db = self.db.clone();
        let job_id = self.job_id;
        let user_id = self.user_id;
        let kind = self.kind.clone();
        let track_id = self.track_id;
        let playlist_id = self.playlist_id;
        let phase = phase.to_string();
        tokio::spawn(async move {
            let data = json!({ "track_id": track_id, "playlist_id": playlist_id, "phase": phase });
            let _ = events::emit(
                &db,
                job_id,
                user_id,
                &kind,
                "running",
                Some(&phase),
                Some(pct as f32),
                &message,
                data,
            )
            .await;
        });
    }
}

#[derive(sqlx::FromRow)]
struct TrackRow {
    id: Uuid,
    title: String,
    artist: Option<String>,
    album: Option<String>,
    duration_ms: Option<i32>,
    isrc: Option<String>,
    deezer_id: Option<i64>,
    track_number: Option<i32>,
    release_year: Option<i32>,
    cover_url: Option<String>,
    cover_path: Option<String>,
}

async fn load_track(state: &AppState, track_id: Uuid) -> Result<TrackRow> {
    sqlx::query_as::<_, TrackRow>(
        r#"
        SELECT t.id, t.title,
               ar.name AS artist,
               al.title AS album,
               t.duration_ms, t.isrc, t.deezer_id, t.track_number,
               COALESCE(t.release_year, al.release_year) AS release_year,
               c.source_url AS cover_url,
               c.storage_path AS cover_path
        FROM tracks t
        LEFT JOIN artists ar ON ar.id = t.primary_artist_id
        LEFT JOIN albums al ON al.id = t.album_id
        LEFT JOIN covers c ON c.id = COALESCE(t.cover_id, al.cover_id)
        WHERE t.id = $1
        "#,
    )
    .bind(track_id)
    .fetch_optional(&state.db)
    .await?
    .ok_or_else(|| anyhow!("track {track_id} no longer exists"))
}

fn to_track(row: &TrackRow) -> Track {
    Track {
        title: row.title.clone(),
        artist: row.artist.clone().unwrap_or_default(),
        album: row.album.clone().unwrap_or_default(),
        duration: row.duration_ms.unwrap_or(0) as f64 / 1000.0,
        isrc: row.isrc.clone().unwrap_or_default(),
        deezer_id: row.deezer_id,
        track_no: row.track_number,
        year: row.release_year.map(|y| y.to_string()).unwrap_or_default(),
        cover: row.cover_url.clone().unwrap_or_default(),
        source: "catalog".into(),
        ..Default::default()
    }
}

#[derive(sqlx::FromRow)]
struct ExistingAudio {
    id: Uuid,
    storage_path: String,
}

async fn existing_library_audio(state: &AppState, track_id: Uuid) -> Result<Option<ExistingAudio>> {
    Ok(sqlx::query_as::<_, ExistingAudio>(
        r#"
        SELECT id, storage_path FROM audio_files
        WHERE track_id = $1 AND scope = 'library' AND status = 'ready'
        ORDER BY is_lossless DESC, bit_depth DESC NULLS LAST,
                 sample_rate DESC NULLS LAST, bitrate_bps DESC NULLS LAST,
                 created_at ASC
        LIMIT 1
        "#,
    )
    .bind(track_id)
    .fetch_optional(&state.db)
    .await?)
}

/// Run a `fetch_audio` or `fetch_preview` job.
pub async fn run_fetch(state: &AppState, job: &JobRow) -> Result<Value> {
    let payload = &job.payload;
    let track_id: Uuid = payload
        .get("track_id")
        .and_then(|v| v.as_str())
        .and_then(|s| Uuid::parse_str(s).ok())
        .ok_or_else(|| anyhow!("fetch job is missing track_id"))?;
    let preview_id: Option<Uuid> = payload
        .get("preview_id")
        .and_then(|v| v.as_str())
        .and_then(|s| Uuid::parse_str(s).ok());
    let force = payload
        .get("force")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let scope = if preview_id.is_some() {
        "preview"
    } else {
        "library"
    };

    let reporter = Reporter::new(state.db.clone(), job, Some(track_id));
    let token = CancellationToken::new();
    let cancel_watcher = spawn_cancel_watcher(state.db.clone(), job.id, token.clone());

    let result = run_fetch_inner(
        state, job, track_id, preview_id, scope, force, &reporter, &token,
    )
    .await;

    cancel_watcher.abort();
    match result {
        Ok(value) => Ok(value),
        Err(e) => {
            if token.is_cancelled() {
                let _ = reporter
                    .state("cancelled", "cancelled", "cancelled by user")
                    .await;
            } else {
                let _ = reporter
                    .state(
                        "failed",
                        "failed",
                        &format!("{e:#}").chars().take(500).collect::<String>(),
                    )
                    .await;
            }
            Err(e)
        }
    }
}

fn spawn_cancel_watcher(
    db: PgPool,
    job_id: Uuid,
    token: CancellationToken,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_secs(2)).await;
            match queue::is_cancelled(&db, job_id).await {
                Ok(true) => {
                    token.cancel();
                    return;
                }
                Ok(false) => {}
                Err(_) => {}
            }
        }
    })
}

#[allow(clippy::too_many_arguments)]
async fn run_fetch_inner(
    state: &AppState,
    job: &JobRow,
    track_id: Uuid,
    preview_id: Option<Uuid>,
    scope: &str,
    force: bool,
    reporter: &Reporter,
    token: &CancellationToken,
) -> Result<Value> {
    let row = load_track(state, track_id).await?;
    let track = to_track(&row);
    let playlist_id: Option<Uuid> = job
        .payload
        .get("playlist_id")
        .and_then(|v| v.as_str())
        .and_then(|s| Uuid::parse_str(s).ok());

    // A preview must still exist. If it was promoted meanwhile, this download
    // becomes a normal library file instead of a private preview.
    let mut promoted_preview = false;
    if let Some(pid) = preview_id {
        #[derive(sqlx::FromRow)]
        struct PreviewState {
            expires_at: chrono::DateTime<chrono::Utc>,
            promoted_at: Option<chrono::DateTime<chrono::Utc>>,
        }
        let preview = sqlx::query_as::<_, PreviewState>(
            "SELECT expires_at, promoted_at FROM previews WHERE id = $1 AND user_id = $2",
        )
        .bind(pid)
        .bind(job.user_id)
        .fetch_optional(&state.db)
        .await?
        .ok_or_else(|| anyhow!("preview no longer exists"))?;
        if preview.promoted_at.is_some() {
            promoted_preview = true;
        } else if preview.expires_at < chrono::Utc::now() {
            bail!("preview expired");
        }
    }
    let mut scope = if scope == "preview" && promoted_preview {
        "library"
    } else {
        scope
    };

    // Already available? Previews can reuse a library variant.
    if let Some(existing) = existing_library_audio(state, track_id).await? {
        if preview_id.is_some() {
            sqlx::query("UPDATE previews SET audio_file_id = $2 WHERE id = $1")
                .bind(preview_id)
                .bind(existing.id)
                .execute(&state.db)
                .await?;
            reporter
                .state(
                    "succeeded",
                    "available",
                    "preview reuses an existing library variant",
                )
                .await;
            return Ok(json!({
                "status": "already_available",
                "audio_id": existing.id,
                "preview_id": preview_id,
                "track_id": track_id,
                "playlist_id": playlist_id,
            }));
        }
        if !force {
            reporter
                .state("succeeded", "available", "track is already available")
                .await;
            return Ok(json!({
                "status": "already_available",
                "audio_id": existing.id,
                "track_id": track_id,
                "playlist_id": playlist_id,
            }));
        }
    }

    if token.is_cancelled() {
        bail!("cancelled");
    }

    reporter
        .state(
            "running",
            "resolving",
            &format!(
                "{} · {} · {:.0}s",
                track.artist, track.album, track.duration
            ),
        )
        .await;

    let staging_key = paths::staging_key(job.id, &format!("{}.part", Uuid::new_v4()));
    let base_tmp = state.storage.absolute(&staging_key);
    if let Some(parent) = base_tmp.parent() {
        tokio::fs::create_dir_all(parent).await?;
    }

    let mut attempts: Vec<Value> = Vec::new();
    let mut acquired: Option<ProviderResult> = None;

    // ---- 1. Soulseek -----------------------------------------------------
    reporter
        .state("running", "searching", "searching Soulseek")
        .await;
    match try_soulseek(state, &track, &base_tmp, reporter, token, &mut attempts).await {
        Ok(Some(result)) => acquired = Some(result),
        Ok(None) => {}
        Err(e) => {
            tracing::warn!(error = %e, "soulseek pipeline error");
            attempts.push(json!({"provider": "soulseek", "ok": false, "error": format!("{e:#}")}));
        }
    }

    // ---- 2. Free tier ----------------------------------------------------
    if acquired.is_none() && !token.is_cancelled() {
        reporter
            .state("running", "downloading", "trying free sources")
            .await;
        if !state.cfg.jamendo_client_id.is_empty() {
            let jam = Jamendo {
                client_id: &state.cfg.jamendo_client_id,
            };
            match jam.fetch(&state.http, &track, &base_tmp).await {
                Ok(Some(r)) => {
                    attempts
                        .push(json!({"provider": "jamendo", "ok": true, "score": r.match_score}));
                    acquired = Some(r);
                }
                Ok(None) => attempts.push(
                    json!({"provider": "jamendo", "ok": false, "error": "no verified match"}),
                ),
                Err(e) => attempts
                    .push(json!({"provider": "jamendo", "ok": false, "error": format!("{e:#}")})),
            }
        }
        if acquired.is_none() && state.cfg.allow_archive {
            match InternetArchive.fetch(&state.http, &track, &base_tmp).await {
                Ok(Some(r)) => {
                    attempts.push(
                        json!({"provider": "archive.org", "ok": true, "score": r.match_score}),
                    );
                    acquired = Some(r);
                }
                Ok(None) => attempts.push(
                    json!({"provider": "archive.org", "ok": false, "error": "no verified match"}),
                ),
                Err(e) => attempts.push(
                    json!({"provider": "archive.org", "ok": false, "error": format!("{e:#}")}),
                ),
            }
        }
    }

    // ---- 3. Lossy web fallback ------------------------------------------
    let allow_lossy = crate::admin::settings::get_bool(
        &state.db,
        crate::admin::settings::ALLOW_LOSSY_FALLBACK,
        state.cfg.allow_lossy,
    )
    .await;
    if acquired.is_none() && !token.is_cancelled() && allow_lossy {
        reporter
            .state("running", "downloading", "trying web fallback")
            .await;
        let work = state.storage.absolute(&paths::staging_key(job.id, "yt"));
        let yt = YtDlp {
            cfg: &state.cfg,
            workdir: &work,
        };
        let note = |msg: String| reporter.progress("downloading", 0.0, msg);
        match yt.fetch(&track, &base_tmp, &note).await {
            Ok(Some(r)) => {
                attempts.push(json!({"provider": "yt-dlp", "ok": true, "score": r.match_score, "source": r.source}));
                acquired = Some(r);
            }
            Ok(None) => attempts
                .push(json!({"provider": "yt-dlp", "ok": false, "error": "no confident match"})),
            Err(e) => {
                attempts.push(json!({"provider": "yt-dlp", "ok": false, "error": format!("{e:#}")}))
            }
        }
    }

    if token.is_cancelled() {
        cleanup(&base_tmp).await;
        bail!("cancelled");
    }

    let Some(result) = acquired else {
        cleanup(&base_tmp).await;
        bail!(explain(&attempts));
    };
    if !result.path.is_file() {
        cleanup(&base_tmp).await;
        bail!("provider reported success but no file exists");
    }

    // ---- 4. Verify -------------------------------------------------------
    reporter
        .state("running", "verifying", "verifying audio")
        .await;
    {
        let _permit = state.ffmpeg_sem.acquire().await;
        let probe = verify::probe(&state.cfg, &result.path).await;
        verify::require_ok(&probe)?;
        let (ok, err) = verify::integrity(&state.cfg, &result.path).await;
        if !ok {
            cleanup(&result.path).await;
            bail!(
                "decode failed (truncated?): {}",
                err.chars().take(120).collect::<String>()
            );
        }
    }

    // ---- 5. Normalize container to real FLAC ----------------------------
    let mut origin_codec = result
        .detail
        .get("codec")
        .and_then(|v| v.as_str())
        .map(str::to_string);
    let origin_bitrate = result
        .detail
        .get("abr")
        .or_else(|| result.detail.get("bitrate"))
        .and_then(|v| v.as_i64());
    let mut converted = false;
    {
        let pre = verify::probe(&state.cfg, &result.path).await;
        if pre.codec.as_deref() != Some("flac") {
            if origin_codec.is_none() {
                origin_codec = pre.codec.clone();
            }
            let conv = result.path.with_extension("conv.flac");
            let sample_fmt = if result.lossless && pre.lossless {
                None
            } else {
                Some("s16")
            };
            {
                // Scope the permit to the transcode only. Holding it while
                // acquiring another below deadlocks once every ffmpeg permit
                // is occupied by a job waiting for a second one.
                let _permit = state.ffmpeg_sem.acquire().await;
                if !verify::transcode(&state.cfg, &result.path, &conv, sample_fmt).await {
                    cleanup(&result.path).await;
                    bail!("transcode failed ({:?})", pre.codec);
                }
            }
            // Remove only the source. `cleanup` also deletes `<path>.conv.flac`,
            // which is the file we are about to rename into place.
            let _ = tokio::fs::remove_file(&result.path).await;
            tokio::fs::rename(&conv, &result.path).await?;
            converted = true;
            let _permit = state.ffmpeg_sem.acquire().await;
            let probe = verify::probe(&state.cfg, &result.path).await;
            let (ok, err) = verify::integrity(&state.cfg, &result.path).await;
            if !probe.ok || !ok {
                cleanup(&result.path).await;
                bail!("verify failed after transcode: {err}");
            }
            attempts.push(json!({"provider": "transcode", "ok": true, "from": origin_codec.clone(), "to": "flac", "sample_fmt": sample_fmt.unwrap_or("preserved")}));
        }
    }

    let final_probe = verify::probe(&state.cfg, &result.path).await;
    if !final_probe.ok {
        cleanup(&result.path).await;
        bail!("unreadable file after normalization");
    }
    let drift = verify::duration_drift(final_probe.duration, track.duration);
    if track.duration > 0.0 && drift > state.cfg.max_duration_drift_sec {
        cleanup(&result.path).await;
        bail!(
            "duration drift {drift:.1}s (got {:.0}s, expected {:.0}s)",
            final_probe.duration,
            track.duration
        );
    }

    // ---- 6. Cover + tags -------------------------------------------------
    let cover = fetch_cover(state, &row).await;
    {
        let _permit = state.ffmpeg_sem.acquire().await;
        let mut extra = vec![
            ("SOURCE".to_string(), result.source.clone()),
            ("LOSSLESS".to_string(), result.lossless.to_string()),
            (
                "PROVENANCE".to_string(),
                if result.lossless {
                    "lossless"
                } else {
                    "transcoded"
                }
                .to_string(),
            ),
            (
                "ORIGIN_CODEC".to_string(),
                origin_codec.clone().unwrap_or_default(),
            ),
            (
                "ORIGIN_BITRATE".to_string(),
                origin_bitrate.map(|v| v.to_string()).unwrap_or_default(),
            ),
            (
                "MATCH_SCORE".to_string(),
                format!("{:.2}", result.match_score),
            ),
        ];
        extra.retain(|(_, v)| !v.is_empty());
        if let Err(e) = verify::tag(
            &state.cfg,
            &result.path,
            &track,
            &extra,
            cover
                .as_ref()
                .map(|(bytes, mime)| (bytes.as_slice(), mime.as_str())),
        )
        .await
        {
            tracing::warn!(error = %e, "tagging failed; keeping untagged audio");
        }
        // Must happen before content hashing: the seek table is part of the
        // stored file and therefore part of its dedup hash. Reuse the tagging
        // permit rather than acquiring a second one (which could deadlock).
        if !verify::add_seekpoints(&result.path).await {
            tracing::warn!(path = %result.path.display(), "could not add FLAC seek points");
        }
    }

    // ---- 7. Promote + DB -------------------------------------------------
    // The user may add the track to a playlist while it is downloading; in
    // that case file it as a library variant, not a private preview.
    if let Some(pid) = preview_id {
        if !promoted_preview {
            let now_promoted: Option<chrono::DateTime<chrono::Utc>> =
                sqlx::query_scalar("SELECT promoted_at FROM previews WHERE id = $1")
                    .bind(pid)
                    .fetch_optional(&state.db)
                    .await?
                    .flatten();
            if now_promoted.is_some() {
                promoted_preview = true;
                scope = "library";
            }
        }
    }

    let audio_id = Uuid::now_v7();
    let content_hash = hash_file(&result.path).await?;
    let key = if scope == "preview" {
        paths::preview_key(
            job.user_id
                .ok_or_else(|| anyhow!("preview job without user"))?,
            preview_id.unwrap_or(audio_id),
        )
    } else {
        paths::audio_key(audio_id)
    };
    let size = state.storage.promote(&result.path, &key).await?;
    reporter.state("running", "filing", "filing audio").await;

    let provenance = if result.lossless {
        "lossless"
    } else {
        "transcoded"
    };
    // `is_lossless` is about the stored container (FLAC); `provenance` is
    // about where the audio was born. A FLAC built from m4a is transcoded.
    let is_lossless = final_probe.lossless;
    let tier = verify::quality_tier(is_lossless, final_probe.bit_depth, provenance);
    let source = map_source(&result.source);
    let duration_ms = (final_probe.duration * 1000.0).round() as i32;

    let inserted: Option<Uuid> = sqlx::query_scalar(
        r#"
        INSERT INTO audio_files
          (id, track_id, storage_path, content_hash, codec, origin_container,
           bit_depth, sample_rate, channels, bitrate_bps, duration_ms, size_bytes,
           is_lossless, provenance, quality_tier, source, source_detail, match_score,
           scope, status, verified_at)
        VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15,$16,$17,$18::float8,$19,'ready',now())
        ON CONFLICT (track_id, content_hash) DO NOTHING
        RETURNING id
        "#,
    )
    .bind(audio_id)
    .bind(track_id)
    .bind(&key)
    .bind(&content_hash)
    .bind(final_probe.codec.as_deref().unwrap_or("flac"))
    .bind(origin_codec.as_deref())
    .bind(final_probe.bit_depth)
    .bind(final_probe.sample_rate)
    .bind(final_probe.channels)
    .bind(final_probe.bit_rate.map(|v| v as i32))
    .bind(duration_ms)
    .bind(size as i64)
    .bind(is_lossless)
    .bind(provenance)
    .bind(tier)
    .bind(source)
    .bind(&result.detail)
    .bind(Some(result.match_score))
    .bind(scope)
    .fetch_optional(&state.db)
    .await?;

    let final_audio_id = match inserted {
        Some(id) => id,
        None => {
            // Identical content already exists for this track; keep that row.
            state.storage.delete(&key).await.ok();
            let existing: Option<(Uuid, String)> = sqlx::query_as(
                "SELECT id, scope FROM audio_files
                 WHERE track_id = $1 AND content_hash = $2 LIMIT 1",
            )
            .bind(track_id)
            .bind(&content_hash)
            .fetch_optional(&state.db)
            .await?;
            let (existing_id, existing_scope) =
                existing.ok_or_else(|| anyhow!("audio insert conflicted but no row found"))?;
            if scope == "library" && existing_scope == "preview" {
                // A byte-identical preview was filed first. Promote it so the
                // library entitlement can actually stream it; otherwise the
                // row stays preview-scoped and cleanup may delete the file.
                sqlx::query(
                    "UPDATE audio_files
                     SET scope = 'library', status = 'ready', updated_at = now()
                     WHERE id = $1",
                )
                .bind(existing_id)
                .execute(&state.db)
                .await?;
            }
            existing_id
        }
    };

    if let Some(pid) = preview_id {
        let updated = sqlx::query("UPDATE previews SET audio_file_id = $2 WHERE id = $1")
            .bind(pid)
            .bind(final_audio_id)
            .execute(&state.db)
            .await?
            .rows_affected();
        if updated == 0 {
            // The preview was deleted while the download was in flight.
            sqlx::query("DELETE FROM audio_files WHERE id = $1")
                .bind(final_audio_id)
                .execute(&state.db)
                .await?;
            state.storage.delete(&key).await.ok();
            bail!("preview removed");
        }
        if promoted_preview {
            sqlx::query(
                "INSERT INTO user_library (user_id, track_id, added_via, source_playlist_id)
                 VALUES ($1, $2, 'preview', $3)
                 ON CONFLICT (user_id, track_id) DO UPDATE SET updated_at = now()",
            )
            .bind(job.user_id)
            .bind(track_id)
            .bind(playlist_id)
            .execute(&state.db)
            .await?;
        }
    }

    // Lyrics are a best-effort follow-up. A failure here (or while the job
    // runs later) must never turn a successful audio acquisition into a
    // failed fetch.
    if let Err(error) = crate::lyrics::enqueue_for_track(state, track_id, false).await {
        tracing::warn!(track_id = %track_id, error = %error, "cannot enqueue lyrics after audio filing");
    }

    reporter
        .state(
            "succeeded",
            if scope == "preview" {
                "preview.ready"
            } else {
                "audio.ready"
            },
            &format!("{} · {:.1} MB", result.source, size as f64 / 1e6),
        )
        .await;

    Ok(json!({
        "status": "acquired",
        "track_id": track_id,
        "playlist_id": playlist_id,
        "audio_id": final_audio_id,
        "preview_id": preview_id,
        "source": result.source,
        "provenance": provenance,
        "is_lossless": is_lossless,
        "quality_tier": tier,
        "bit_depth": final_probe.bit_depth,
        "sample_rate": final_probe.sample_rate,
        "duration": final_probe.duration,
        "size_bytes": size,
        "score": result.match_score,
        "converted": converted,
        "attempts": attempts,
    }))
}

fn map_source(source: &str) -> &'static str {
    if source.starts_with("soulseek") {
        "soulseek"
    } else if source.starts_with("yt-dlp") || source.starts_with("ytdlp") {
        "ytdlp"
    } else if source.starts_with("archive") {
        "archive"
    } else if source.starts_with("jamendo") {
        "jamendo"
    } else if source == "library" {
        "local"
    } else {
        "unknown"
    }
}

async fn fetch_cover(state: &AppState, row: &TrackRow) -> Option<(Vec<u8>, String)> {
    let mut fetched = match row.cover_url.as_deref() {
        Some(url) => crate::catalog::covers::fetch_cover_bytes(url).await,
        None => None,
    };
    if fetched.is_none() {
        if let Some(path) = &row.cover_path {
            if let Ok(data) = tokio::fs::read(state.storage.absolute(path)).await {
                if !data.is_empty() && data.len() <= crate::catalog::covers::MAX_COVER_BYTES {
                    fetched = Some((data, "image/jpeg".to_string()));
                }
            }
        }
    }
    let (bytes, mime) = fetched?;
    // Cache by content hash and link it to the track when possible.
    let hash = blake3::hash(&bytes).to_hex().to_string();
    let key = paths::cover_key(&hash);
    if !state.storage.exists(&key).await {
        if let Some(parent) = state.storage.absolute(&key).parent() {
            let _ = tokio::fs::create_dir_all(parent).await;
        }
        let _ = tokio::fs::write(state.storage.absolute(&key), &bytes).await;
    }
    let cover_id = Uuid::now_v7();
    let inserted: Option<Uuid> = sqlx::query_scalar(
        r#"
        INSERT INTO covers (id, content_hash, storage_path, mime, source_url)
        VALUES ($1, $2, $3, $4, $5)
        ON CONFLICT (content_hash) DO NOTHING
        RETURNING id
        "#,
    )
    .bind(cover_id)
    .bind(&hash)
    .bind(&key)
    .bind(&mime)
    .bind(row.cover_url.as_deref())
    .fetch_optional(&state.db)
    .await
    .ok()
    .flatten();
    let final_id = match inserted {
        Some(id) => Some(id),
        None => sqlx::query_scalar::<_, Uuid>("SELECT id FROM covers WHERE content_hash = $1")
            .bind(&hash)
            .fetch_optional(&state.db)
            .await
            .ok()
            .flatten(),
    };
    if let Some(id) = final_id {
        let _ = sqlx::query("UPDATE tracks SET cover_id = COALESCE(cover_id, $2) WHERE id = $1")
            .bind(row.id)
            .bind(id)
            .execute(&state.db)
            .await;
    }
    Some((bytes, mime))
}

async fn cleanup(path: &Path) {
    let _ = tokio::fs::remove_file(path).await;
    let _ = tokio::fs::remove_file(path.with_extension("conv.flac")).await;
}

/// Hash a file without loading it into memory. Large archive downloads run
/// concurrently with the rest of the fetch pool, so `fs::read` could exhaust
/// RAM on a few multi-hundred-megabyte files.
async fn hash_file(path: &Path) -> Result<String> {
    use tokio::io::AsyncReadExt;
    let mut file = tokio::fs::File::open(path).await?;
    let mut hasher = blake3::Hasher::new();
    let mut buf = vec![0u8; 1024 * 1024];
    loop {
        let read = file.read(&mut buf).await?;
        if read == 0 {
            break;
        }
        hasher.update(&buf[..read]);
    }
    Ok(hasher.finalize().to_hex().to_string())
}

fn explain(attempts: &[Value]) -> String {
    let mut bits: Vec<String> = Vec::new();
    let ss: Vec<&Value> = attempts
        .iter()
        .filter(|a| a.get("provider").and_then(|v| v.as_str()) == Some("soulseek"))
        .collect();
    if !ss.is_empty() {
        let peers = ss
            .iter()
            .filter_map(|a| a.get("peers").and_then(|v| v.as_u64()))
            .max()
            .unwrap_or(0);
        let worked = ss
            .iter()
            .any(|a| a.get("ok").and_then(|v| v.as_bool()).unwrap_or(false));
        if peers == 0 {
            bits.push("no Soulseek peer had it".into());
        } else if worked {
            bits.push(format!(
                "Soulseek found {peers} peers but every download failed (queues/bans - retry usually fixes this)"
            ));
        } else {
            bits.push(format!(
                "{peers} Soulseek peers but no version scored high enough"
            ));
        }
    }
    for provider in ["jamendo", "archive.org"] {
        if attempts
            .iter()
            .any(|a| a.get("provider").and_then(|v| v.as_str()) == Some(provider))
            && !attempts.iter().any(|a| {
                a.get("provider").and_then(|v| v.as_str()) == Some(provider)
                    && a.get("ok").and_then(|v| v.as_bool()).unwrap_or(false)
            })
        {
            bits.push(format!("nothing verified on {provider}"));
        }
    }
    if attempts
        .iter()
        .any(|a| a.get("provider").and_then(|v| v.as_str()) == Some("yt-dlp"))
        && !attempts.iter().any(|a| {
            a.get("provider").and_then(|v| v.as_str()) == Some("yt-dlp")
                && a.get("ok").and_then(|v| v.as_bool()).unwrap_or(false)
        })
    {
        bits.push("web fallback found no confident match".into());
    }
    if bits.is_empty() {
        "no provider produced a file".into()
    } else {
        bits.join("; ")
    }
}

// ---------------------------------------------------------------------------
// Soulseek search + peer racing
// ---------------------------------------------------------------------------

async fn try_soulseek(
    state: &AppState,
    track: &Track,
    base_tmp: &Path,
    reporter: &Reporter,
    token: &CancellationToken,
    attempts: &mut Vec<Value>,
) -> Result<Option<ProviderResult>> {
    let pool = SoulseekPool::from_config(&state.cfg)?;
    if !pool.alive().await {
        attempts.push(json!({"provider": "soulseek", "ok": false, "error": "slskd not reachable / not logged in"}));
        return Ok(None);
    }
    let root = resolve_downloads_root(state, &pool).await;
    let queries: Vec<String> = track
        .queries()
        .into_iter()
        .take(state.cfg.max_search_attempts)
        .collect();
    if queries.is_empty() {
        return Ok(None);
    }

    let mut all_good: Vec<Candidate> = Vec::new();
    let mut cand_node: std::collections::HashMap<(String, String), usize> =
        std::collections::HashMap::new();
    let mut seen: std::collections::HashSet<(String, String)> = std::collections::HashSet::new();
    let mut tried: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut stats: Vec<(String, usize)> = Vec::new();

    for query in &queries {
        if token.is_cancelled() {
            return Ok(None);
        }
        reporter
            .state("running", "searching", &format!("searching: {query}"))
            .await;
        let search_progress = |p: SearchProgress| {
            reporter.progress(
                "searching",
                0.0,
                format!(
                    "\"{}\" {} peers ({} files)",
                    truncate(query, 22),
                    p.peers,
                    p.files
                ),
            );
        };
        let (node, responses) = pool
            .search(
                query,
                Some(state.cfg.search_timeout_ms),
                Some(&search_progress),
            )
            .await;
        stats.push((query.clone(), responses.len()));

        let Some(node) = node else {
            attempts.push(json!({"provider": "soulseek", "query": query, "ok": false, "error": "no live node"}));
            continue;
        };
        let cands = collect(&responses, track);
        let good: Vec<Candidate> = cands
            .iter()
            .filter(|c| c.score >= state.cfg.accept_score)
            .cloned()
            .collect();
        attempts.push(json!({
            "provider": "soulseek",
            "query": query,
            "ok": !good.is_empty(),
            "peers": responses.len(),
            "candidates": cands.len(),
            "timeout_ms": state.cfg.search_timeout_ms,
            "top": good.iter().take(3).map(|c| c.to_json()).collect::<Vec<_>>(),
            "error": if good.is_empty() { Some("no candidate above threshold") } else { None },
        }));
        for c in &good {
            let key = (c.username.clone(), c.filename.clone());
            if seen.insert(key.clone()) {
                cand_node.insert(key, node);
                all_good.push(c.clone());
            }
        }

        let groups = eligible_groups(&all_good, &cand_node, &tried);
        if groups.is_empty() {
            reporter.progress(
                "searching",
                0.0,
                format!(
                    "\"{}\" {} peers, nothing usable",
                    truncate(query, 22),
                    responses.len()
                ),
            );
            continue;
        }
        reporter
            .state("running", "downloading", "racing peers")
            .await;
        let race_secs = state.cfg.race_timeout.min(state.cfg.track_timeout);
        if let Some(win) = race_nodes(
            &pool, groups, base_tmp, &root, &mut tried, token, reporter, race_secs,
        )
        .await
        {
            return Ok(Some(win));
        }
        reporter.progress("searching", 0.0, "peers failed, trying next query".into());
    }

    if all_good.is_empty() && !stats.is_empty() {
        let best_q = stats
            .iter()
            .max_by_key(|(_, n)| *n)
            .map(|(q, _)| q.clone())
            .unwrap_or_else(|| queries[0].clone());
        reporter
            .state(
                "running",
                "searching",
                &format!("escalating search: {best_q}"),
            )
            .await;
        let search_progress = |p: SearchProgress| {
            reporter.progress(
                "searching",
                0.0,
                format!("\"{}\" {} peers", truncate(&best_q, 22), p.peers),
            );
        };
        let (node, responses) = pool
            .search(
                &best_q,
                Some(state.cfg.search_timeout_ms_retry),
                Some(&search_progress),
            )
            .await;
        if let Some(node) = node {
            let cands = collect(&responses, track);
            let good: Vec<Candidate> = cands
                .iter()
                .filter(|c| c.score >= state.cfg.accept_score)
                .cloned()
                .collect();
            attempts.push(json!({
                "provider": "soulseek",
                "query": best_q,
                "ok": !good.is_empty(),
                "peers": responses.len(),
                "candidates": cands.len(),
                "timeout_ms": state.cfg.search_timeout_ms_retry,
                "top": good.iter().take(3).map(|c| c.to_json()).collect::<Vec<_>>(),
            }));
            for c in &good {
                let key = (c.username.clone(), c.filename.clone());
                if seen.insert(key.clone()) {
                    cand_node.insert(key, node);
                    all_good.push(c.clone());
                }
            }
            let groups = eligible_groups(&all_good, &cand_node, &tried);
            if !groups.is_empty() {
                let race_secs = state.cfg.race_timeout.min(state.cfg.track_timeout);
                return Ok(race_nodes(
                    &pool, groups, base_tmp, &root, &mut tried, token, reporter, race_secs,
                )
                .await);
            }
        }
    }
    Ok(None)
}

fn truncate(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

async fn resolve_downloads_root(state: &AppState, pool: &SoulseekPool) -> PathBuf {
    if let Some(configured) = &state.cfg.slskd_downloads_dir {
        if configured.is_dir() {
            return configured.clone();
        }
    }
    if let Some(reported) = pool.downloads_dir().await {
        let path = PathBuf::from(reported);
        if path.is_dir() {
            return path;
        }
    }
    state.storage.absolute(paths::slskd_downloads_relative())
}

fn key(c: &Candidate) -> (String, String) {
    (c.username.clone(), c.filename.clone())
}

fn eligible_groups(
    all_good: &[Candidate],
    cand_node: &std::collections::HashMap<(String, String), usize>,
    tried: &std::collections::HashSet<String>,
) -> Vec<(usize, Vec<Candidate>)> {
    let mut pool: Vec<Candidate> = all_good
        .iter()
        .filter(|c| !tried.contains(&c.username))
        .cloned()
        .collect();
    let lossless: Vec<Candidate> = pool.iter().filter(|c| c.lossless()).cloned().collect();
    if !lossless.is_empty() {
        pool = lossless;
    }
    if pool.is_empty() {
        return Vec::new();
    }
    pool.sort_by(|a, b| {
        b.score
            .partial_cmp(&a.score)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| (b.slots_free as i32).cmp(&(a.slots_free as i32)))
            .then_with(|| a.queue_length.cmp(&b.queue_length))
    });
    let top_tier = pool[0].tier();
    let mut tier: Vec<Candidate> = pool
        .iter()
        .filter(|c| c.tier() == top_tier)
        .cloned()
        .collect();
    if tier.is_empty() {
        tier = pool;
    }

    let mut groups: std::collections::HashMap<usize, Vec<Candidate>> =
        std::collections::HashMap::new();
    for cand in tier {
        if let Some(node) = cand_node.get(&key(&cand)) {
            groups.entry(*node).or_default().push(cand);
        }
    }
    let mut out = Vec::new();
    for (node, mut cands) in groups {
        cands.sort_by(|a, b| {
            (!a.slots_free)
                .cmp(&(!b.slots_free))
                .then_with(|| a.queue_length.cmp(&b.queue_length))
                .then_with(|| {
                    b.score
                        .partial_cmp(&a.score)
                        .unwrap_or(std::cmp::Ordering::Equal)
                })
        });
        cands.truncate(MAX_PARALLEL_PEERS);
        out.push((node, cands));
    }
    out
}

#[allow(clippy::too_many_arguments)]
async fn race_nodes(
    pool: &SoulseekPool,
    groups: Vec<(usize, Vec<Candidate>)>,
    base_tmp: &Path,
    root: &Path,
    tried: &mut std::collections::HashSet<String>,
    token: &CancellationToken,
    reporter: &Reporter,
    race_secs: u64,
) -> Option<ProviderResult> {
    let total: usize = groups.iter().map(|(_, c)| c.len()).sum();
    reporter.progress("downloading", 0.0, format!("racing {total} peer(s)"));
    let mut set: JoinSet<(usize, Option<ProviderResult>, PathBuf)> = JoinSet::new();
    let race_token = token.child_token();
    for (node, cands) in groups {
        for c in &cands {
            tried.insert(c.username.clone());
        }
        let group_tmp = PathBuf::from(format!("{}.node{}.part", base_tmp.display(), node));
        let client = pool.nodes()[node].clone();
        let root = root.to_path_buf();
        let child = race_token.child_token();
        let reporter = reporter.clone();
        set.spawn(async move {
            let result = race_group(&client, cands, &group_tmp, &root, &child, &reporter).await;
            (node, result, group_tmp)
        });
    }

    let deadline = Instant::now() + Duration::from_secs(race_secs);
    let mut winner: Option<ProviderResult> = None;
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            break;
        }
        match tokio::time::timeout(remaining, set.join_next()).await {
            Ok(Some(Ok((_node, Some(result), _)))) => {
                winner = Some(result);
                break;
            }
            Ok(Some(Ok(_))) | Ok(Some(Err(_))) => continue,
            Ok(None) => break,
            Err(_) => break,
        }
    }
    race_token.cancel();
    set.abort_all();
    while set.join_next().await.is_some() {}

    let win = winner?;
    // Move the winning group file onto the canonical staging path and sweep
    // the other per-peer parts.
    if win.path != base_tmp
        && tokio::fs::rename(&win.path, base_tmp).await.is_err()
        && copy_then_remove(&win.path, base_tmp).await.is_err()
    {
        return None;
    }
    sweep_parts(base_tmp).await;
    Some(ProviderResult {
        path: base_tmp.to_path_buf(),
        ..win
    })
}

async fn race_group(
    client: &SoulseekClient,
    racers: Vec<Candidate>,
    group_tmp: &Path,
    root: &Path,
    token: &CancellationToken,
    reporter: &Reporter,
) -> Option<ProviderResult> {
    let mut set: JoinSet<Option<ProviderResult>> = JoinSet::new();
    let race_token = token.child_token();
    for (i, cand) in racers.into_iter().enumerate() {
        let part = PathBuf::from(format!(
            "{}.{}.{}.part",
            group_tmp.display(),
            sanitize(&cand.username),
            i
        ));
        let client = client.clone();
        let root = root.to_path_buf();
        let child = race_token.child_token();
        let reporter = reporter.clone();
        set.spawn(async move { one_peer(&client, &cand, &part, &root, &child, &reporter).await });
    }

    let deadline = Instant::now() + Duration::from_secs(600);
    let mut winner = None;
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            break;
        }
        match tokio::time::timeout(remaining, set.join_next()).await {
            Ok(Some(Ok(Some(result)))) => {
                winner = Some(result);
                break;
            }
            Ok(Some(Ok(None))) | Ok(Some(Err(_))) => continue,
            Ok(None) => break,
            Err(_) => break,
        }
    }
    race_token.cancel();
    set.abort_all();
    while set.join_next().await.is_some() {}
    winner
}

fn sanitize(name: &str) -> String {
    name.chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .take(12)
        .collect()
}

async fn one_peer(
    client: &SoulseekClient,
    cand: &Candidate,
    part: &Path,
    root: &Path,
    token: &CancellationToken,
    reporter: &Reporter,
) -> Option<ProviderResult> {
    let before = snapshot(root);
    let progress = |p: DownloadProgress| {
        let human = match p.state.as_str() {
            "queued_remotely" | "queued_locally" => "queued".to_string(),
            "inprogress" => "downloading".to_string(),
            "initializing" => "starting".to_string(),
            other => other.replace('_', " "),
        };
        reporter.progress(
            "downloading",
            p.percent,
            format!(
                "{} {:.0}% {}",
                truncate(&cand.username, 12),
                p.percent,
                truncate(&human, 18)
            ),
        );
    };
    let result = client
        .download(cand, 600, 45, 15, 20_000, Some(&progress), Some(token))
        .await;

    let local = if result.ok {
        find_downloaded(cand, root, &before).or_else(|| locate_existing(cand, root))
    } else {
        // The peer may have delivered it on an earlier attempt.
        locate_existing(cand, root)
    };
    let Some(local) = local else {
        if !result.ok {
            reporter.progress(
                "downloading",
                0.0,
                format!(
                    "{} {}",
                    truncate(&cand.username, 12),
                    truncate(&result.state, 26)
                ),
            );
        }
        return None;
    };
    if copy_then_remove(&local, part).await.is_err() {
        return None;
    }
    reporter.progress(
        "downloading",
        100.0,
        format!("got it from {}", truncate(&cand.username, 18)),
    );

    Some(ProviderResult {
        path: part.to_path_buf(),
        lossless: cand.lossless(),
        source: "soulseek".into(),
        match_score: cand.score,
        detail: json!({
            "username": cand.username,
            "filename": cand.filename,
            "bit_depth": cand.bit_depth,
            "sample_rate": cand.sample_rate,
            "codec": cand.ext.trim_start_matches('.'),
            "abr": if !cand.lossless() {
                cand.length.filter(|l| *l > 0.0).map(|l| (cand.size as f64 * 8.0 / l) as i64)
            } else { None },
        }),
    })
}

async fn copy_then_remove(src: &Path, dest: &Path) -> std::io::Result<()> {
    if tokio::fs::rename(src, dest).await.is_ok() {
        return Ok(());
    }
    tokio::fs::copy(src, dest).await?;
    let _ = tokio::fs::remove_file(src).await;
    Ok(())
}

async fn sweep_parts(base_tmp: &Path) {
    let Some(dir) = base_tmp.parent() else { return };
    let Some(base) = base_tmp.file_name().and_then(|s| s.to_str()) else {
        return;
    };
    let mut entries = match tokio::fs::read_dir(dir).await {
        Ok(e) => e,
        Err(_) => return,
    };
    while let Ok(Some(entry)) = entries.next_entry().await {
        if let Some(name) = entry.file_name().to_str() {
            if name.starts_with(base) && entry.path() != base_tmp {
                let _ = tokio::fs::remove_file(entry.path()).await;
            }
        }
    }
}

/// Promote a preview's audio into the permanent library (rename only, no
/// re-download). Called by the `promote_preview` job.
pub async fn promote_preview(state: &AppState, job: &JobRow) -> Result<Value> {
    let preview_id: Uuid = job
        .payload
        .get("preview_id")
        .and_then(|v| v.as_str())
        .and_then(|s| Uuid::parse_str(s).ok())
        .ok_or_else(|| anyhow!("promote_preview missing preview_id"))?;
    let playlist_id: Option<Uuid> = job
        .payload
        .get("playlist_id")
        .and_then(|v| v.as_str())
        .and_then(|s| Uuid::parse_str(s).ok());

    #[derive(sqlx::FromRow)]
    struct Row {
        user_id: Uuid,
        track_id: Uuid,
        audio_file_id: Option<Uuid>,
    }
    let preview = sqlx::query_as::<_, Row>(
        "SELECT user_id, track_id, audio_file_id FROM previews WHERE id = $1",
    )
    .bind(preview_id)
    .fetch_optional(&state.db)
    .await?
    .ok_or_else(|| anyhow!("preview no longer exists"))?;

    if let Some(audio_id) = preview.audio_file_id {
        #[derive(sqlx::FromRow)]
        struct Audio {
            scope: String,
            storage_path: String,
        }
        let audio =
            sqlx::query_as::<_, Audio>("SELECT scope, storage_path FROM audio_files WHERE id = $1")
                .bind(audio_id)
                .fetch_optional(&state.db)
                .await?;
        if let Some(audio) = audio {
            if audio.scope == "preview" {
                let new_key = paths::audio_key(audio_id);
                state.storage.ensure_parent(&new_key).await?;
                let from = state.storage.absolute(&audio.storage_path);
                let to = state.storage.absolute(&new_key);
                if from.is_file() && tokio::fs::rename(&from, &to).await.is_err() {
                    tokio::fs::copy(&from, &to).await?;
                    let _ = tokio::fs::remove_file(&from).await;
                }
                sqlx::query(
                    "UPDATE audio_files SET scope = 'library', storage_path = $2, updated_at = now()
                     WHERE id = $1",
                )
                .bind(audio_id)
                .bind(&new_key)
                .execute(&state.db)
                .await?;
            }
        }
    }

    sqlx::query("UPDATE previews SET promoted_at = now() WHERE id = $1")
        .bind(preview_id)
        .execute(&state.db)
        .await?;
    sqlx::query(
        "INSERT INTO user_library (user_id, track_id, added_via, source_playlist_id)
         VALUES ($1, $2, 'preview', $3)
         ON CONFLICT (user_id, track_id) DO UPDATE SET updated_at = now()",
    )
    .bind(preview.user_id)
    .bind(preview.track_id)
    .bind(playlist_id)
    .execute(&state.db)
    .await?;

    if let Err(error) = crate::lyrics::enqueue_for_track(state, preview.track_id, false).await {
        tracing::warn!(
            track_id = %preview.track_id,
            error = %error,
            "cannot enqueue lyrics after preview promotion"
        );
    }

    events::emit(
        &state.db,
        job.id,
        job.user_id,
        &job.kind,
        "succeeded",
        Some("promoted"),
        None,
        "preview promoted to library",
        json!({"track_id": preview.track_id, "preview_id": preview_id, "playlist_id": playlist_id}),
    )
    .await?;

    Ok(json!({
        "status": "promoted",
        "preview_id": preview_id,
        "track_id": preview.track_id,
        "playlist_id": playlist_id,
    }))
}

/// Cleanup job: delete expired previews and their private files.
pub async fn cleanup_previews(state: &AppState, job: &JobRow) -> Result<Value> {
    #[derive(sqlx::FromRow)]
    struct Row {
        id: Uuid,
        audio_file_id: Option<Uuid>,
    }
    let expired = sqlx::query_as::<_, Row>(
        "SELECT id, audio_file_id FROM previews
         WHERE expires_at < now() AND promoted_at IS NULL
         LIMIT 500",
    )
    .fetch_all(&state.db)
    .await?;

    let mut files = 0;
    for preview in &expired {
        if let Some(audio_id) = preview.audio_file_id {
            #[derive(sqlx::FromRow)]
            struct Audio {
                scope: String,
                storage_path: String,
            }
            if let Some(audio) = sqlx::query_as::<_, Audio>(
                "SELECT scope, storage_path FROM audio_files WHERE id = $1",
            )
            .bind(audio_id)
            .fetch_optional(&state.db)
            .await?
            {
                if audio.scope == "preview" {
                    let referenced: i64 = sqlx::query_scalar(
                        "SELECT count(*) FROM previews WHERE audio_file_id = $1 AND id <> $2",
                    )
                    .bind(audio_id)
                    .bind(preview.id)
                    .fetch_one(&state.db)
                    .await?;
                    if referenced == 0 {
                        state.storage.delete(&audio.storage_path).await.ok();
                        sqlx::query("DELETE FROM audio_files WHERE id = $1")
                            .bind(audio_id)
                            .execute(&state.db)
                            .await?;
                        files += 1;
                    }
                }
            }
        }
        sqlx::query("DELETE FROM previews WHERE id = $1")
            .bind(preview.id)
            .execute(&state.db)
            .await?;
    }

    events::emit(
        &state.db,
        job.id,
        job.user_id,
        &job.kind,
        "succeeded",
        Some("cleanup"),
        None,
        &format!(
            "removed {} expired preview(s), {} file(s)",
            expired.len(),
            files
        ),
        json!({}),
    )
    .await?;
    Ok(json!({"status": "ok", "previews_removed": expired.len(), "files_removed": files}))
}

/// Recheck job: re-run acquisition for transcoded tracks in a user's library.
pub async fn run_recheck(state: &AppState, job: &JobRow) -> Result<Value> {
    let user_id = job
        .user_id
        .ok_or_else(|| anyhow!("recheck requires a user"))?;
    let explicit_track: Option<Uuid> = job
        .payload
        .get("track_id")
        .and_then(|v| v.as_str())
        .and_then(|s| Uuid::parse_str(s).ok());
    let limit = job
        .payload
        .get("limit")
        .and_then(|v| v.as_i64())
        .unwrap_or(50)
        .min(200);

    let track_ids: Vec<Uuid> = if let Some(track) = explicit_track {
        vec![track]
    } else {
        sqlx::query_scalar(
            r#"
            SELECT DISTINCT ul.track_id
            FROM user_library ul
            JOIN audio_files af ON af.track_id = ul.track_id
            WHERE ul.user_id = $1 AND af.status = 'ready' AND af.scope = 'library'
              AND af.provenance <> 'lossless'
            LIMIT $2
            "#,
        )
        .bind(user_id)
        .bind(limit)
        .fetch_all(&state.db)
        .await?
    };

    let mut upgraded = 0;
    let failed = 0;
    for (index, track_id) in track_ids.iter().enumerate() {
        let payload = json!({
            "track_id": track_id,
            "force": true,
            "recheck": true,
        });
        let sub = queue::enqueue(
            &state.db,
            crate::jobs::kinds::JobKind::FetchAudio,
            Some(user_id),
            payload,
            Some(200),
        )
        .await
        .map_err(|e| anyhow!("cannot enqueue recheck fetch: {e}"))?;
        events::emit(
            &state.db,
            job.id,
            job.user_id,
            &job.kind,
            "running",
            Some("enqueued"),
            Some((index + 1) as f32 / track_ids.len().max(1) as f32),
            &format!("queued recheck for track {track_id}"),
            json!({"track_id": track_id, "child_job_id": sub.id}),
        )
        .await
        .ok();
        upgraded += 1;
    }
    let _ = failed;
    Ok(json!({
        "status": "ok",
        "tracks_queued": upgraded,
        "child_jobs": track_ids.len(),
    }))
}

/// Startup helper: adopt slskd's reported downloads directory.
pub async fn adopt_slskd_downloads(state: &AppState) -> Option<PathBuf> {
    let pool = SoulseekPool::from_config(&state.cfg).ok()?;
    let reported = pool.downloads_dir().await?;
    let path = PathBuf::from(reported);
    path.is_dir().then_some(path)
}

#[cfg(test)]
mod hash_tests {
    use super::hash_file;

    #[tokio::test]
    async fn hashes_files_in_chunks_matching_blake3() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("audio.bin");
        let payload = vec![7u8; 3 * 1024 * 1024 + 17];
        tokio::fs::write(&path, &payload).await.unwrap();
        assert_eq!(
            hash_file(&path).await.unwrap(),
            blake3::hash(&payload).to_hex().to_string()
        );
    }
}
