//! Spotify OAuth (Authorization Code + PKCE), linking, listing and import
//! dispatch.

use axum::extract::{Path, Query, State};
use axum::response::Redirect;
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use base64::Engine;
use chrono::{DateTime, Duration, Utc};
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

use crate::auth::extractors::AuthUser;
use crate::auth::password::{random_token, sha256};
use crate::error::{ApiResult, AppError};
use crate::jobs::kinds::JobKind;
use crate::jobs::queue;
use crate::spotify::{client, SCOPES};
use crate::state::AppState;

const STATE_TTL_MINUTES: i64 = 15;

fn state_prefix(hash: &[u8]) -> String {
    hash.iter()
        .take(4)
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn require_spotify(state: &AppState) -> ApiResult<()> {
    if state.cfg.spotify_enabled() {
        Ok(())
    } else {
        Err(AppError::new(
            axum::http::StatusCode::SERVICE_UNAVAILABLE,
            "spotify_sync_failed",
            "Spotify is not configured",
            "The administrator has not configured a Spotify application.",
        ))
    }
}

pub async fn status(State(state): State<AppState>, user: AuthUser) -> ApiResult<Json<Value>> {
    let account = client::load_account(&state, user.id).await?;
    let configured = state.cfg.spotify_enabled();
    Ok(Json(match account {
        Some(account) => json!({
            "linked": true,
            // Kept for older clients that read `connected`.
            "connected": true,
            "configured": configured,
            "spotify_user_id": account.spotify_user_id,
            "display_name": account.display_name,
            "email": account.email,
            "scopes": account.scopes,
            "token_expires_at": account.expires_at,
            "enabled": configured,
        }),
        None => json!({
            "linked": false,
            "connected": false,
            "configured": configured,
            "enabled": configured,
        }),
    }))
}

pub async fn connect(State(state): State<AppState>, user: AuthUser) -> ApiResult<Json<Value>> {
    require_spotify(&state)?;
    let oauth_state = random_token(32);
    let verifier = random_token(48);
    let challenge =
        base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(sha256(verifier.as_bytes()));
    let state_hash = sha256(oauth_state.as_bytes());
    let verifier_enc = crate::spotify::encrypt(&state.cfg, verifier.as_bytes())
        .map_err(|e| AppError::internal(format!("cannot encrypt PKCE verifier: {e}")))?;

    sqlx::query(
        "INSERT INTO oauth_states
            (id, user_id, provider, state_hash, pkce_verifier_encrypted, expires_at)
         VALUES ($1, $2, 'spotify', $3, $4, $5)",
    )
    .bind(Uuid::now_v7())
    .bind(user.id)
    .bind(&state_hash)
    .bind(verifier_enc)
    .bind(Utc::now() + Duration::minutes(STATE_TTL_MINUTES))
    .execute(&state.db)
    .await?;
    tracing::info!(
        user_id = %user.id,
        state = %state_prefix(&state_hash),
        expires_in_minutes = STATE_TTL_MINUTES,
        "Spotify OAuth state created"
    );

    let url = format!(
        "https://accounts.spotify.com/authorize?response_type=code&client_id={}&redirect_uri={}&scope={}&state={}&code_challenge_method=S256&code_challenge={}",
        urlencoding::encode(&state.cfg.spotify_client_id),
        urlencoding::encode(&state.cfg.spotify_redirect_uri),
        urlencoding::encode(SCOPES),
        urlencoding::encode(&oauth_state),
        urlencoding::encode(&challenge),
    );
    Ok(Json(
        json!({"authorize_url": url, "expires_in": STATE_TTL_MINUTES * 60}),
    ))
}

#[derive(Debug, Deserialize)]
pub struct CallbackQuery {
    pub code: Option<String>,
    pub state: Option<String>,
    pub error: Option<String>,
}

pub async fn callback(
    State(state): State<AppState>,
    Query(query): Query<CallbackQuery>,
) -> ApiResult<Redirect> {
    require_spotify(&state)?;
    if let Some(error) = query.error {
        return Err(AppError::bad_request(
            "spotify_sync_failed",
            format!("Spotify authorization failed: {error}"),
        ));
    }
    let (Some(code), Some(oauth_state)) = (query.code, query.state) else {
        return Err(AppError::validation("code and state are required"));
    };
    let oauth_state = oauth_state.trim();
    let state_hash = sha256(oauth_state.as_bytes());

    #[derive(sqlx::FromRow)]
    struct StateRow {
        id: Uuid,
        user_id: Uuid,
        pkce_verifier_encrypted: Vec<u8>,
        used_at: Option<DateTime<Utc>>,
        expires_at: DateTime<Utc>,
    }
    let row = sqlx::query_as::<_, StateRow>(
        "SELECT id, user_id, pkce_verifier_encrypted, used_at, expires_at
         FROM oauth_states
         WHERE state_hash = $1 AND provider = 'spotify'",
    )
    .bind(&state_hash)
    .fetch_optional(&state.db)
    .await?;

    let row = match row {
        Some(row) if row.used_at.is_some() => {
            let linked = sqlx::query_scalar::<_, bool>(
                "SELECT EXISTS (SELECT 1 FROM spotify_accounts WHERE user_id = $1)",
            )
            .bind(row.user_id)
            .fetch_one(&state.db)
            .await?;
            if linked {
                return Ok(Redirect::to(&format!(
                    "{}?status=connected",
                    state.cfg.spotify_success_redirect
                )));
            }
            tracing::warn!(
                user_id = %row.user_id,
                state = %state_prefix(&state_hash),
                "Spotify OAuth callback replayed an already-used state"
            );
            return Err(AppError::bad_request(
                "invalid_credentials",
                "This Spotify link was already used. Start linking again from Settings.",
            ));
        }
        Some(row) if row.expires_at <= Utc::now() => {
            tracing::warn!(
                user_id = %row.user_id,
                state = %state_prefix(&state_hash),
                "Spotify OAuth callback used an expired state"
            );
            return Err(AppError::bad_request(
                "invalid_credentials",
                "The Spotify link expired. Start linking again from Settings.",
            ));
        }
        Some(row) => row,
        None => {
            tracing::warn!(
                state = %state_prefix(&state_hash),
                state_len = oauth_state.len(),
                "Spotify OAuth callback received an unknown state"
            );
            return Err(AppError::bad_request(
                "invalid_credentials",
                "OAuth state is invalid or expired. Start linking again from Settings.",
            ));
        }
    };

    let verifier = crate::spotify::decrypt(&state.cfg, &row.pkce_verifier_encrypted)
        .map_err(|e| AppError::internal(format!("cannot decrypt PKCE verifier: {e}")))?;
    let verifier = String::from_utf8_lossy(&verifier).to_string();

    let resp = state
        .http
        .post(client::TOKEN_URL)
        .form(&[
            ("grant_type", "authorization_code"),
            ("code", code.as_str()),
            ("redirect_uri", state.cfg.spotify_redirect_uri.as_str()),
            ("client_id", state.cfg.spotify_client_id.as_str()),
            ("client_secret", state.cfg.spotify_client_secret.as_str()),
            ("code_verifier", verifier.as_str()),
        ])
        .send()
        .await
        .map_err(|e| AppError::internal(format!("Spotify token exchange failed: {e}")))?;
    let status = resp.status();
    let token_value: Value = resp.json().await.unwrap_or(Value::Null);
    if !status.is_success() {
        let recently_linked = sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS (SELECT 1 FROM spotify_accounts
                            WHERE user_id = $1 AND updated_at > now() - interval '2 minutes')",
        )
        .bind(row.user_id)
        .fetch_one(&state.db)
        .await
        .unwrap_or(false);
        if recently_linked {
            let _ = sqlx::query(
                "UPDATE oauth_states SET used_at = now() WHERE id = $1 AND used_at IS NULL",
            )
            .bind(row.id)
            .execute(&state.db)
            .await;
            return Ok(Redirect::to(&format!(
                "{}?status=connected",
                state.cfg.spotify_success_redirect
            )));
        }
        return Err(AppError::new(
            axum::http::StatusCode::BAD_GATEWAY,
            "spotify_sync_failed",
            "Spotify token exchange failed",
            token_value
                .get("error_description")
                .and_then(|v| v.as_str())
                .unwrap_or("Spotify rejected the authorization code")
                .to_string(),
        ));
    }
    let access = token_value
        .get("access_token")
        .and_then(|v| v.as_str())
        .ok_or_else(|| AppError::internal("Spotify response has no access_token"))?;
    let refresh = token_value
        .get("refresh_token")
        .and_then(|v| v.as_str())
        .ok_or_else(|| AppError::internal("Spotify response has no refresh_token"))?;
    let expires_in = token_value
        .get("expires_in")
        .and_then(|v| v.as_i64())
        .unwrap_or(3600);
    let scopes: Vec<String> = token_value
        .get("scope")
        .and_then(|v| v.as_str())
        .map(|s| s.split_whitespace().map(str::to_string).collect())
        .unwrap_or_default();

    let me = client::me(&state, access).await?;
    let spotify_user_id = me
        .get("id")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    if spotify_user_id.is_empty() {
        return Err(AppError::internal("Spotify profile has no id"));
    }
    let display_name = me
        .get("display_name")
        .and_then(|v| v.as_str())
        .unwrap_or(&spotify_user_id)
        .to_string();
    let email = me.get("email").and_then(|v| v.as_str()).map(str::to_string);

    let access_enc = crate::spotify::encrypt(&state.cfg, access.as_bytes())
        .map_err(|e| AppError::internal(format!("cannot encrypt access token: {e}")))?;
    let refresh_enc = crate::spotify::encrypt(&state.cfg, refresh.as_bytes())
        .map_err(|e| AppError::internal(format!("cannot encrypt refresh token: {e}")))?;
    let expires_at = Utc::now() + Duration::seconds(expires_in.max(60));

    sqlx::query(
        "INSERT INTO spotify_accounts
            (id, user_id, spotify_user_id, display_name, email,
             access_token_enc, refresh_token_enc, token_expires_at, scopes)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)
         ON CONFLICT (user_id) DO UPDATE SET
             spotify_user_id = EXCLUDED.spotify_user_id,
             display_name = EXCLUDED.display_name,
             email = EXCLUDED.email,
             access_token_enc = EXCLUDED.access_token_enc,
             refresh_token_enc = EXCLUDED.refresh_token_enc,
             token_expires_at = EXCLUDED.token_expires_at,
             scopes = EXCLUDED.scopes,
             updated_at = now()",
    )
    .bind(Uuid::now_v7())
    .bind(row.user_id)
    .bind(&spotify_user_id)
    .bind(&display_name)
    .bind(&email)
    .bind(access_enc)
    .bind(refresh_enc)
    .bind(expires_at)
    .bind(&scopes)
    .execute(&state.db)
    .await
    .map_err(|e| match e {
        sqlx::Error::Database(db) if db.is_unique_violation() => AppError::conflict(
            "conflict",
            "That Spotify account is already linked to another user",
        ),
        other => other.into(),
    })?;

    crate::audit::record(
        &state.db,
        Some(row.user_id),
        "spotify.linked",
        Some("spotify_account"),
        Some(&spotify_user_id),
        None,
        json!({"display_name": display_name}),
    )
    .await;

    let consumed =
        sqlx::query("UPDATE oauth_states SET used_at = now() WHERE id = $1 AND used_at IS NULL")
            .bind(row.id)
            .execute(&state.db)
            .await?;
    if consumed.rows_affected() == 0 {
        tracing::warn!(
            user_id = %row.user_id,
            "Spotify OAuth state was consumed concurrently"
        );
    }

    Ok(Redirect::to(&format!(
        "{}?status=connected",
        state.cfg.spotify_success_redirect
    )))
}

pub async fn disconnect(State(state): State<AppState>, user: AuthUser) -> ApiResult<Json<Value>> {
    let affected = sqlx::query("DELETE FROM spotify_accounts WHERE user_id = $1")
        .bind(user.id)
        .execute(&state.db)
        .await?
        .rows_affected();
    crate::audit::record(
        &state.db,
        Some(user.id),
        "spotify.unlinked",
        Some("spotify_account"),
        Some(&user.id.to_string()),
        None,
        json!({}),
    )
    .await;
    Ok(Json(json!({"unlinked": affected > 0})))
}

#[derive(Debug, Deserialize)]
pub struct LimitQuery {
    pub limit: Option<i64>,
    pub offset: Option<i64>,
}

pub async fn list_playlists(
    State(state): State<AppState>,
    user: AuthUser,
    Query(query): Query<LimitQuery>,
) -> ApiResult<Json<Value>> {
    require_spotify(&state)?;
    let (_, token) = client::ensure_session(&state, user.id).await?;
    let limit = query.limit.unwrap_or(50).clamp(1, 50);
    let offset = query.offset.unwrap_or(0).max(0);
    let url = format!(
        "{}/me/playlists?limit={limit}&offset={offset}",
        client::API_BASE
    );
    let value = client::get_json(&state, &token, &url).await?;
    let items: Vec<Value> = value
        .get("items")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .map(|item| {
            json!({
                "id": item.get("id"),
                "name": item.get("name"),
                "description": item.get("description"),
                "public": item.get("public"),
                "owner": item.get("owner").and_then(|o| o.get("display_name")),
                "track_count": item
                    .get("items")
                    .and_then(|t| t.get("total"))
                    .or_else(|| item.get("tracks").and_then(|t| t.get("total"))),
                "snapshot_id": item.get("snapshot_id"),
                "image": item.get("images").and_then(|i| i.as_array()).and_then(|a| a.first()).and_then(|i| i.get("url")),
            })
        })
        .collect();
    let total = value
        .get("total")
        .and_then(|v| v.as_i64())
        .unwrap_or(items.len() as i64);
    Ok(Json(json!({
        "items": items,
        "total": total,
        "next_offset": if offset + limit < total { Some(offset + limit) } else { None },
    })))
}

pub async fn list_playlist_tracks(
    State(state): State<AppState>,
    user: AuthUser,
    Path(spotify_playlist_id): Path<String>,
    Query(query): Query<LimitQuery>,
) -> ApiResult<Json<Value>> {
    require_spotify(&state)?;
    let (_, token) = client::ensure_session(&state, user.id).await?;
    let limit = query.limit.unwrap_or(50).clamp(1, 50);
    let offset = query.offset.unwrap_or(0).max(0);
    let url = format!(
        "{}/playlists/{}/items?limit={limit}&offset={offset}&additional_types=track",
        client::API_BASE,
        spotify_playlist_id
    );
    let value = client::get_json(&state, &token, &url).await?;
    let items = simplify_items(&value);
    let total = value
        .get("total")
        .and_then(|v| v.as_i64())
        .unwrap_or(items.len() as i64);
    Ok(Json(json!({
        "items": items,
        "total": total,
        "next_offset": if offset + limit < total { Some(offset + limit) } else { None },
    })))
}

pub fn simplify_items(value: &Value) -> Vec<Value> {
    value
        .get("items")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .filter_map(|item| {
            let track = item.get("track").or_else(|| item.get("item"));
            let track = track?;
            if track.is_null() {
                return Some(json!({"unavailable": true, "kind": "unavailable"}));
            }
            if track.get("is_local").and_then(|v| v.as_bool()) == Some(true) {
                return Some(json!({"unavailable": true, "kind": "local_file"}));
            }
            if track.get("type").and_then(|v| v.as_str()) == Some("episode") {
                return Some(json!({"unavailable": true, "kind": "episode"}));
            }
            let artists: Vec<String> = track
                .get("artists")
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|a| a.get("name").and_then(|n| n.as_str()).map(str::to_string))
                        .collect()
                })
                .unwrap_or_default();
            Some(json!({
                "spotify_id": track.get("id"),
                "uri": track.get("uri"),
                "title": track.get("name"),
                "artists": artists,
                "album": track.get("album").and_then(|a| a.get("name")),
                "album_release_date": track.get("album").and_then(|a| a.get("release_date")),
                "cover": track
                    .get("album")
                    .and_then(|a| a.get("images"))
                    .and_then(|i| i.as_array())
                    .and_then(|a| a.first())
                    .and_then(|i| i.get("url")),
                "duration_ms": track.get("duration_ms"),
                "isrc": track.get("external_ids").and_then(|e| e.get("isrc")),
                "unavailable": false,
            }))
        })
        .collect()
}

#[derive(Debug, Deserialize)]
pub struct ImportRequest {
    pub playlist_id: Option<Uuid>,
    pub spotify_playlist_id: Option<String>,
    pub name: Option<String>,
}

pub async fn import_playlist(
    State(state): State<AppState>,
    user: AuthUser,
    Json(body): Json<ImportRequest>,
) -> ApiResult<Json<Value>> {
    require_spotify(&state)?;
    let account = client::load_account(&state, user.id)
        .await?
        .ok_or_else(|| {
            AppError::new(
                axum::http::StatusCode::CONFLICT,
                "spotify_not_connected",
                "Spotify is not connected",
                "Link a Spotify account first.",
            )
        })?;
    let _ = account;

    let (playlist_id, spotify_id) = if let Some(playlist_id) = body.playlist_id {
        #[derive(sqlx::FromRow)]
        struct Row {
            owner_user_id: Uuid,
            spotify_playlist_id: Option<String>,
        }
        let row = sqlx::query_as::<_, Row>(
            "SELECT owner_user_id, spotify_playlist_id FROM playlists WHERE id = $1",
        )
        .bind(playlist_id)
        .fetch_optional(&state.db)
        .await?
        .ok_or_else(|| AppError::not_found("not_found", "Playlist not found"))?;
        if row.owner_user_id != user.id && !user.is_admin() {
            return Err(AppError::forbidden(
                "forbidden",
                "Only the owner can import",
            ));
        }
        let spotify_id = row
            .spotify_playlist_id
            .ok_or_else(|| AppError::validation("playlist is not linked to Spotify"))?;
        (playlist_id, spotify_id)
    } else {
        let spotify_id = body
            .spotify_playlist_id
            .ok_or_else(|| AppError::validation("spotify_playlist_id is required"))?;
        let (_, token) = client::ensure_session(&state, user.id).await?;
        let meta = client::get_json(
            &state,
            &token,
            &format!("{}/playlists/{spotify_id}", client::API_BASE),
        )
        .await?;
        let name = body
            .name
            .or_else(|| {
                meta.get("name")
                    .and_then(|v| v.as_str())
                    .map(str::to_string)
            })
            .unwrap_or_else(|| "Spotify playlist".to_string());
        // Importing a playlist that is already linked should refresh it, not
        // fail on the (owner, spotify_playlist_id) unique index.
        let existing: Option<Uuid> = sqlx::query_scalar(
            "SELECT id FROM playlists
             WHERE owner_user_id = $1 AND spotify_playlist_id = $2",
        )
        .bind(user.id)
        .bind(&spotify_id)
        .fetch_optional(&state.db)
        .await?;
        if let Some(id) = existing {
            (id, spotify_id)
        } else {
            let id = Uuid::now_v7();
            sqlx::query(
                "INSERT INTO playlists
                    (id, owner_user_id, name, description, source, spotify_playlist_id,
                     spotify_owner_id, sync_enabled)
                 VALUES ($1, $2, $3, $4, 'spotify', $5, $6, true)",
            )
            .bind(id)
            .bind(user.id)
            .bind(&name)
            .bind(
                meta.get("description")
                    .and_then(|v| v.as_str())
                    .unwrap_or(""),
            )
            .bind(&spotify_id)
            .bind(
                meta.get("owner")
                    .and_then(|o| o.get("id"))
                    .and_then(|v| v.as_str()),
            )
            .execute(&state.db)
            .await?;
            (id, spotify_id)
        }
    };

    let job = queue::enqueue(
        &state.db,
        JobKind::ImportSpotifyPlaylist,
        Some(user.id),
        json!({"playlist_id": playlist_id, "spotify_playlist_id": spotify_id}),
        None,
    )
    .await?;
    Ok(Json(json!({"playlist_id": playlist_id, "job_id": job.id})))
}

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/spotify/status", get(status))
        .route("/spotify/connect", get(connect))
        .route("/spotify/callback", get(callback))
        .route("/spotify", delete(disconnect))
        .route("/spotify/playlists", get(list_playlists))
        .route(
            "/spotify/playlists/{spotify_playlist_id}/tracks",
            get(list_playlist_tracks),
        )
        .route("/spotify/import", post(import_playlist))
}
