//! Router composition and middleware.

use std::net::SocketAddr;
use std::sync::atomic::Ordering;
use std::time::Duration;

use axum::extract::{ConnectInfo, Request, State};
use axum::http::{header, HeaderName, HeaderValue, Method, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use serde_json::json;
use tower_http::compression::predicate::{DefaultPredicate, NotForContentType, Predicate};
use tower_http::compression::CompressionLayer;
use tower_http::cors::{Any, CorsLayer};
use tower_http::limit::RequestBodyLimitLayer;
use tower_http::set_header::SetResponseHeaderLayer;
use tower_http::timeout::TimeoutLayer;
use tower_http::trace::TraceLayer;
use uuid::Uuid;

use crate::admin;
use crate::auth;
use crate::catalog;
use crate::error::{AppError, REQUEST_ID};
use crate::jobs;
use crate::library;
use crate::lyrics;
use crate::openapi;
use crate::playlists;
use crate::previews;
use crate::rate_limit;
use crate::spotify;
use crate::state::AppState;
use crate::streaming;
use crate::web::status_page;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

async fn request_context(State(_state): State<AppState>, req: Request, next: Next) -> Response {
    let peer = req
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|connect| connect.0.ip());
    let incoming = req
        .headers()
        .get("x-request-id")
        .and_then(|v| v.to_str().ok())
        .filter(|v| v.len() <= 128)
        .map(str::to_string)
        .unwrap_or_else(|| Uuid::now_v7().to_string());

    let mut response = rate_limit::PEER_IP
        .scope(peer, REQUEST_ID.scope(incoming.clone(), next.run(req)))
        .await;
    if let Ok(value) = HeaderValue::from_str(&incoming) {
        response.headers_mut().insert("x-request-id", value);
    }
    response
}

async fn live() -> StatusCode {
    StatusCode::OK
}

async fn ready(State(state): State<AppState>) -> Response {
    let db_ok = sqlx::query_scalar::<_, i32>("SELECT 1")
        .fetch_one(&state.db)
        .await
        .is_ok();

    let probe_file = state.cfg.data_dir.join(".ready-probe");
    let storage_ok = tokio::fs::write(&probe_file, b"ok").await.is_ok();
    if storage_ok {
        let _ = tokio::fs::remove_file(&probe_file).await;
    }
    let free_gb = state.storage.free_space_gb().await.unwrap_or(0.0);

    let body = json!({
        "ok": db_ok && storage_ok,
        "database": db_ok,
        "storage": storage_ok,
        "free_gb": (free_gb * 100.0).round() / 100.0,
        "slskd_configured": !state.cfg.slskd_urls.is_empty(),
        "spotify_configured": state.cfg.spotify_enabled(),
        "version": VERSION,
    });
    if db_ok && storage_ok {
        (StatusCode::OK, Json(body)).into_response()
    } else {
        (StatusCode::SERVICE_UNAVAILABLE, Json(body)).into_response()
    }
}

async fn info(State(state): State<AppState>) -> Response {
    let registration_enabled =
        admin::settings::registration_enabled(&state.db, state.cfg.registration_enabled).await;
    Json(json!({
        "name": state.cfg.server_name,
        "version": VERSION,
        "registration_enabled": registration_enabled,
        "spotify_enabled": state.cfg.spotify_enabled(),
        "server_password_required": state.cfg.instance_gate_enabled(),
    }))
    .into_response()
}

async fn openapi_handler(
    State(state): State<AppState>,
    headers: axum::http::HeaderMap,
) -> Result<Json<serde_json::Value>, AppError> {
    if !state.cfg.openapi_public {
        let token = auth::extractors::bearer_token(&headers).ok_or_else(|| {
            AppError::unauthorized("invalid_credentials", "Administrator access is required")
        })?;
        let claims = auth::tokens::verify_access_token(&state.cfg, token)
            .map_err(|_| AppError::unauthorized("invalid_credentials", "Invalid token"))?;
        let user = auth::extractors::load_user(&state, claims.sub).await?;
        if user.token_version != claims.token_version {
            return Err(AppError::unauthorized(
                "invalid_credentials",
                "Access token has been revoked",
            ));
        }
        if !user.is_admin() {
            return Err(AppError::forbidden(
                "forbidden",
                "Administrator access is required",
            ));
        }
    }
    Ok(Json(openapi::document(&state.cfg)))
}

async fn swagger() -> axum::response::Html<&'static str> {
    axum::response::Html(
        r#"<!doctype html><html><head><meta charset="utf-8">
<title>Sonzeer API</title>
<link rel="stylesheet" href="https://unpkg.com/swagger-ui-dist@5/swagger-ui.css"></head>
<body><div id="swagger-ui"></div>
<script src="https://unpkg.com/swagger-ui-dist@5/swagger-ui-bundle.js"></script>
<script>SwaggerUIBundle({url:'/api/v1/openapi.json',dom_id:'#swagger-ui'});</script>
</body></html>"#,
    )
}

async fn metrics(State(state): State<AppState>) -> Result<Response, AppError> {
    if !state.cfg.metrics_enabled {
        return Err(AppError::not_found("not_found", "Metrics are disabled"));
    }
    let users: i64 = sqlx::query_scalar("SELECT count(*) FROM users WHERE deleted_at IS NULL")
        .fetch_one(&state.db)
        .await?;
    let tracks: i64 = sqlx::query_scalar("SELECT count(*) FROM tracks")
        .fetch_one(&state.db)
        .await?;
    let audio: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM audio_files WHERE status = 'ready' AND scope = 'library'",
    )
    .fetch_one(&state.db)
    .await?;
    let queue = jobs::queue::queue_depth(&state.db).await?;
    let mut body = format!(
        "# HELP sonzeer_users Total active users\n# TYPE sonzeer_users gauge\nsonzeer_users {users}\n\
         # HELP sonzeer_tracks Catalog tracks\n# TYPE sonzeer_tracks gauge\nsonzeer_tracks {tracks}\n\
         # HELP sonzeer_audio_ready Ready library audio files\n# TYPE sonzeer_audio_ready gauge\nsonzeer_audio_ready {audio}\n"
    );
    for (status, count) in queue {
        body.push_str(&format!("sonzeer_jobs{{status=\"{status}\"}} {count}\n"));
    }
    let stats = &state.search_stats;
    body.push_str(&format!(
        "# HELP sonzeer_search_local_total Local catalog searches\n\
         # TYPE sonzeer_search_local_total counter\n\
         sonzeer_search_local_total {}\n\
         # HELP sonzeer_search_local_empty Local searches with no matches\n\
         # TYPE sonzeer_search_local_empty counter\n\
         sonzeer_search_local_empty {}\n\
         # HELP sonzeer_search_remote_total Remote catalog searches\n\
         # TYPE sonzeer_search_remote_total counter\n\
         sonzeer_search_remote_total {}\n\
         # HELP sonzeer_search_remote_empty Remote searches with no matches\n\
         # TYPE sonzeer_search_remote_empty counter\n\
         sonzeer_search_remote_empty {}\n\
         # HELP sonzeer_search_remote_failed Remote searches that failed upstream\n\
         # TYPE sonzeer_search_remote_failed counter\n\
         sonzeer_search_remote_failed {}\n",
        stats.local_total.load(Ordering::Relaxed),
        stats.local_empty.load(Ordering::Relaxed),
        stats.remote_total.load(Ordering::Relaxed),
        stats.remote_empty.load(Ordering::Relaxed),
        stats.remote_failed.load(Ordering::Relaxed),
    ));
    Ok((
        StatusCode::OK,
        [(header::CONTENT_TYPE, "text/plain; version=0.0.4")],
        body,
    )
        .into_response())
}

pub fn build(state: AppState) -> Router {
    let api = Router::new()
        .merge(auth::routes::routes())
        .merge(catalog::routes::routes())
        .merge(lyrics::routes())
        .merge(library::routes::routes())
        .merge(playlists::routes::routes())
        .merge(spotify::oauth::routes())
        .merge(previews::routes::routes())
        .merge(jobs::routes::routes())
        .merge(admin::routes::routes())
        .merge(streaming::routes())
        .route("/info", get(info))
        .route("/openapi.json", get(openapi_handler))
        .route("/swagger-ui", get(swagger));

    let mut app = Router::new()
        .route(
            "/",
            get(move |State(state): State<AppState>| async move {
                status_page::render(&state.cfg.server_name, VERSION)
            }),
        )
        .route("/health/live", get(live))
        .route("/health/ready", get(ready))
        .route("/swagger-ui", get(swagger))
        .route("/metrics", get(metrics))
        .nest("/api/v1", api)
        .layer(RequestBodyLimitLayer::new(1024 * 1024))
        .layer(
            CompressionLayer::new().compress_when(
                DefaultPredicate::new()
                    .and(NotForContentType::const_new("audio/"))
                    .and(NotForContentType::const_new("video/"))
                    .and(NotForContentType::const_new("application/octet-stream"))
                    .and(NotForContentType::const_new("application/zip")),
            ),
        )
        .layer(TimeoutLayer::with_status_code(
            StatusCode::REQUEST_TIMEOUT,
            Duration::from_secs(120),
        ))
        .layer(TraceLayer::new_for_http())
        .layer(SetResponseHeaderLayer::overriding(
            header::X_CONTENT_TYPE_OPTIONS,
            HeaderValue::from_static("nosniff"),
        ))
        .layer(SetResponseHeaderLayer::overriding(
            header::REFERRER_POLICY,
            HeaderValue::from_static("no-referrer"),
        ))
        .layer(SetResponseHeaderLayer::overriding(
            HeaderName::from_static("x-frame-options"),
            HeaderValue::from_static("DENY"),
        ))
        .layer(middleware::from_fn_with_state(
            state.clone(),
            request_context,
        ))
        .with_state(state.clone());

    if !state.cfg.cors_allowed_origins.is_empty() {
        let mut cors = CorsLayer::new()
            .allow_methods([
                Method::GET,
                Method::POST,
                Method::PATCH,
                Method::PUT,
                Method::DELETE,
                Method::HEAD,
                Method::OPTIONS,
            ])
            .allow_headers([
                header::AUTHORIZATION,
                header::CONTENT_TYPE,
                header::ACCEPT,
                header::RANGE,
                header::IF_MATCH,
                HeaderName::from_static("x-sonzeer-server-password"),
                HeaderName::from_static("last-event-id"),
            ])
            .expose_headers([
                header::ETAG,
                header::CONTENT_RANGE,
                header::ACCEPT_RANGES,
                header::RETRY_AFTER,
                HeaderName::from_static("x-request-id"),
            ]);
        let mut origins = Vec::new();
        for origin in &state.cfg.cors_allowed_origins {
            if let Ok(value) = origin.parse::<HeaderValue>() {
                origins.push(value);
            }
        }
        if origins.is_empty() {
            cors = cors.allow_origin(Any);
        } else {
            cors = cors.allow_origin(origins);
        }
        app = app.layer(cors);
    }
    app
}
