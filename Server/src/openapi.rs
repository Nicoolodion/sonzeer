//! OpenAPI 3.1 contract served at `/api/v1/openapi.json`.
//!
//! This is maintained next to the router so client codegen never drifts from
//! the server. Schema names match the DTOs in `catalog`, `auth` and `jobs`.

use serde_json::{json, Value};

use crate::config::Config;

fn op(summary: &str, tag: &str, auth: bool) -> Value {
    json!({
        "summary": summary,
        "tags": [tag],
        "security": if auth { json!([{"bearerAuth": []}]) } else { json!([]) },
        "responses": {
            "200": {"description": "Success"},
            "400": {"$ref": "#/components/responses/Problem"},
            "401": {"$ref": "#/components/responses/Problem"},
            "403": {"$ref": "#/components/responses/Problem"},
            "404": {"$ref": "#/components/responses/Problem"},
            "429": {"$ref": "#/components/responses/Problem"},
            "500": {"$ref": "#/components/responses/Problem"}
        }
    })
}

pub fn document(cfg: &Config) -> Value {
    let mut paths = serde_json::Map::new();
    let mut add = |path: &str, method: &str, value: Value| {
        let entry = paths.entry(path.to_string()).or_insert_with(|| json!({}));
        if let Some(obj) = entry.as_object_mut() {
            obj.insert(method.to_string(), value);
        }
    };

    // System
    add(
        "/health/live",
        "get",
        op("Process liveness", "system", false),
    );
    add(
        "/health/ready",
        "get",
        op("Database and storage readiness", "system", false),
    );
    add(
        "/api/v1/info",
        "get",
        op("Server name, version and capabilities", "system", false),
    );
    add(
        "/api/v1/openapi.json",
        "get",
        op("This document", "system", false),
    );
    add(
        "/api/v1/connect",
        "post",
        op(
            "Validate the instance password and read capabilities",
            "auth",
            false,
        ),
    );
    add(
        "/api/v1/auth/register",
        "post",
        op("Create an account", "auth", false),
    );
    add(
        "/api/v1/auth/login",
        "post",
        op("Username/password login", "auth", false),
    );
    add(
        "/api/v1/auth/refresh",
        "post",
        op("Rotate tokens", "auth", false),
    );
    add(
        "/api/v1/auth/logout",
        "post",
        op("Revoke the presented refresh token", "auth", true),
    );
    add(
        "/api/v1/auth/logout-all",
        "post",
        op("Revoke every session", "auth", true),
    );
    add("/api/v1/auth/me", "get", op("Current user", "auth", true));
    add(
        "/api/v1/auth/me",
        "patch",
        op("Update display name or email", "auth", true),
    );
    add(
        "/api/v1/auth/password",
        "post",
        op("Change password (bumps token_version)", "auth", true),
    );
    add(
        "/api/v1/auth/sessions",
        "get",
        op("Active refresh sessions", "auth", true),
    );
    add(
        "/api/v1/auth/sessions/{session_id}",
        "delete",
        op("Revoke one session", "auth", true),
    );

    // Catalog
    add(
        "/api/v1/search",
        "get",
        op("Search the global catalog", "catalog", true),
    );
    add(
        "/api/v1/search/remote",
        "get",
        op("Deezer metadata candidates", "catalog", true),
    );
    add(
        "/api/v1/artists",
        "get",
        op("List or search artists", "catalog", true),
    );
    add(
        "/api/v1/artists/{artist_id}",
        "get",
        op("Artist detail", "catalog", true),
    );
    add(
        "/api/v1/artists/{artist_id}/albums",
        "get",
        op("Artist albums", "catalog", true),
    );
    add(
        "/api/v1/artists/{artist_id}/tracks",
        "get",
        op("Artist tracks", "catalog", true),
    );
    add(
        "/api/v1/artists/{artist_id}/image",
        "get",
        op("Artist image bytes", "catalog", true),
    );
    add(
        "/api/v1/albums",
        "get",
        op("List or search albums", "catalog", true),
    );
    add(
        "/api/v1/albums/{album_id}",
        "get",
        op("Album detail", "catalog", true),
    );
    add(
        "/api/v1/albums/{album_id}/tracks",
        "get",
        op("Album tracklist", "catalog", true),
    );
    add(
        "/api/v1/albums/{album_id}/cover",
        "get",
        op("Album cover bytes", "catalog", true),
    );
    add(
        "/api/v1/tracks",
        "get",
        op("List or search tracks", "catalog", true),
    );
    add("/api/v1/tracks/resolve", "post", {
        let mut value = op(
            "Resolve remote metadata (Deezer candidate) to a catalog track",
            "catalog",
            true,
        );
        value["requestBody"] = json!({
            "required": true,
            "content": {"application/json": {
                "schema": {"$ref": "#/components/schemas/TrackResolveRequest"}
            }}
        });
        value["responses"]["200"] = json!({
            "description": "The existing or newly created track",
            "content": {"application/json": {
                "schema": {"$ref": "#/components/schemas/Track"}
            }}
        });
        value
    });
    add(
        "/api/v1/tracks/{track_id}",
        "get",
        op("Track detail with audio variants", "catalog", true),
    );
    add(
        "/api/v1/tracks/{track_id}/audio",
        "get",
        op("All audio variants", "catalog", true),
    );
    add(
        "/api/v1/tracks/{track_id}/cover",
        "get",
        op("Track cover bytes", "catalog", true),
    );
    add(
        "/api/v1/tracks/{track_id}/fetch",
        "post",
        op(
            "Queue acquisition (entitlement required)",
            "acquisition",
            true,
        ),
    );
    add(
        "/api/v1/tracks/{track_id}/preview",
        "post",
        op("Create a 24h preview", "previews", true),
    );
    add(
        "/api/v1/tracks/{track_id}/save",
        "post",
        op("Save to personal library", "library", true),
    );
    add(
        "/api/v1/tracks/{track_id}/save",
        "delete",
        op("Remove from personal library", "library", true),
    );
    add("/api/v1/tracks/{track_id}/lyrics", "get", {
        let mut value = op("Read or queue lyrics for a track", "lyrics", true);
        value["responses"]["200"] = json!({
            "description": "Stored lyrics, or a queued job",
            "content": {"application/json": {
                "schema": {"$ref": "#/components/schemas/LyricsResponse"}
            }}
        });
        value
    });
    add("/api/v1/tracks/{track_id}/lyrics/refresh", "post", {
        let mut value = op("Force a fresh lyrics lookup", "lyrics", true);
        value["responses"]["200"] = json!({
            "description": "A new fetch is queued",
            "content": {"application/json": {
                "schema": {"$ref": "#/components/schemas/LyricsResponse"}
            }}
        });
        value
    });

    // Library
    add(
        "/api/v1/me/library",
        "get",
        op("Saved tracks", "library", true),
    );
    add(
        "/api/v1/me/library/{track_id}",
        "delete",
        op("Remove a saved track", "library", true),
    );
    add(
        "/api/v1/me/favorites/{track_id}",
        "put",
        op("Favorite a track", "library", true),
    );
    add(
        "/api/v1/me/favorites/{track_id}",
        "delete",
        op("Unfavorite a track", "library", true),
    );
    add(
        "/api/v1/me/history",
        "get",
        op("Play history", "library", true),
    );
    add(
        "/api/v1/me/history",
        "post",
        op("Record a playback", "library", true),
    );
    add(
        "/api/v1/me/history",
        "delete",
        op("Clear play history", "library", true),
    );

    // Playlists
    add(
        "/api/v1/playlists",
        "get",
        op("Own and public playlists", "playlists", true),
    );
    add(
        "/api/v1/playlists",
        "post",
        op(
            "Create a local or Spotify-linked playlist",
            "playlists",
            true,
        ),
    );
    add(
        "/api/v1/playlists/{playlist_id}",
        "get",
        op("Playlist detail", "playlists", true),
    );
    add(
        "/api/v1/playlists/{playlist_id}",
        "patch",
        op("Rename or change visibility", "playlists", true),
    );
    add(
        "/api/v1/playlists/{playlist_id}",
        "delete",
        op("Delete a playlist", "playlists", true),
    );
    add(
        "/api/v1/playlists/{playlist_id}/tracks",
        "get",
        op("Ordered playlist tracks", "playlists", true),
    );
    add(
        "/api/v1/playlists/{playlist_id}/tracks",
        "post",
        op(
            "Add tracks (promotes previews, pushes Spotify)",
            "playlists",
            true,
        ),
    );
    add(
        "/api/v1/playlists/{playlist_id}/tracks/{track_id}",
        "delete",
        op("Remove a track", "playlists", true),
    );
    add(
        "/api/v1/playlists/{playlist_id}/tracks/order",
        "put",
        op("Reorder with If-Match", "playlists", true),
    );
    add(
        "/api/v1/playlists/{playlist_id}/fetch",
        "post",
        op("Fetch missing audio", "playlists", true),
    );
    add(
        "/api/v1/playlists/{playlist_id}/recheck-lossless",
        "post",
        op("Upgrade transcoded tracks", "playlists", true),
    );
    add(
        "/api/v1/playlists/{playlist_id}/sync",
        "post",
        op("Pull Spotify changes", "spotify", true),
    );
    add(
        "/api/v1/playlists/{playlist_id}/sync/spotify",
        "post",
        op("Push local order to Spotify", "spotify", true),
    );
    add(
        "/api/v1/playlists/{playlist_id}/sync-issues",
        "get",
        op("Unresolved Spotify issues", "spotify", true),
    );
    add(
        "/api/v1/playlists/{playlist_id}/events",
        "get",
        op("SSE playlist progress", "events", true),
    );

    // Previews
    add(
        "/api/v1/previews",
        "get",
        op("Active previews", "previews", true),
    );
    add(
        "/api/v1/previews",
        "post",
        op("Create a preview", "previews", true),
    );
    add(
        "/api/v1/previews/{preview_id}",
        "get",
        op("Preview status", "previews", true),
    );
    add(
        "/api/v1/previews/{preview_id}",
        "delete",
        op("Delete a preview", "previews", true),
    );
    add(
        "/api/v1/previews/{preview_id}/stream",
        "get",
        op("Stream a preview", "previews", true),
    );

    // Jobs and events
    add("/api/v1/jobs", "get", op("Own jobs", "jobs", true));
    add(
        "/api/v1/jobs/{job_id}",
        "get",
        op("Job detail", "jobs", true),
    );
    add(
        "/api/v1/jobs/{job_id}/events",
        "get",
        op("SSE job progress with Last-Event-ID", "events", true),
    );
    add(
        "/api/v1/jobs/{job_id}/cancel",
        "post",
        op("Request cancellation", "jobs", true),
    );
    add(
        "/api/v1/jobs/{job_id}/retry",
        "post",
        op("Retry a failed job", "jobs", true),
    );
    add(
        "/api/v1/events",
        "get",
        op("User-scoped SSE", "events", true),
    );

    // Streaming
    add(
        "/api/v1/audio/{audio_file_id}/stream",
        "get",
        op("Range stream an audio variant", "streaming", true),
    );
    add(
        "/api/v1/audio/{audio_file_id}/stream",
        "head",
        op("Audio metadata", "streaming", true),
    );
    add(
        "/api/v1/tracks/{track_id}/stream",
        "get",
        op("Stream the best matching variant", "streaming", true),
    );
    add(
        "/api/v1/tracks/{track_id}/stream-token",
        "post",
        op("Signed stream URL", "streaming", true),
    );
    add(
        "/api/v1/audio/{audio_file_id}/download",
        "get",
        op("Download original FLAC", "streaming", true),
    );

    // Spotify
    add(
        "/api/v1/spotify/status",
        "get",
        op("Link status", "spotify", true),
    );
    add(
        "/api/v1/spotify/connect",
        "get",
        op("Authorization URL", "spotify", true),
    );
    add(
        "/api/v1/spotify/callback",
        "get",
        op("OAuth callback", "spotify", false),
    );
    add(
        "/api/v1/spotify",
        "delete",
        op("Unlink Spotify", "spotify", true),
    );
    add(
        "/api/v1/spotify/playlists",
        "get",
        op("List Spotify playlists", "spotify", true),
    );
    add(
        "/api/v1/spotify/playlists/{spotify_playlist_id}/tracks",
        "get",
        op("Preview Spotify playlist contents", "spotify", true),
    );
    add(
        "/api/v1/spotify/import",
        "post",
        op("Import a Spotify playlist", "spotify", true),
    );

    // Admin
    add("/api/v1/admin/lyrics/backfill", "post", {
        let mut value = op(
            "Queue lyrics for ready library tracks without a cached result",
            "admin",
            true,
        );
        value["requestBody"] = json!({
            "required": false,
            "content": {"application/json": {
                "schema": {
                    "type": "object",
                    "properties": {
                        "limit": {"type": "integer", "minimum": 1, "maximum": 500, "default": 200}
                    }
                }
            }}
        });
        value["responses"]["200"] = json!({
            "description": "Number of lyrics jobs queued",
            "content": {"application/json": {
                "schema": {
                    "type": "object",
                    "properties": {"queued": {"type": "integer"}}
                }
            }}
        });
        value
    });

    for (path, method, summary) in [
        ("/api/v1/admin/users", "get", "List users"),
        ("/api/v1/admin/users", "post", "Create a user"),
        ("/api/v1/admin/users/{user_id}", "get", "User detail"),
        (
            "/api/v1/admin/users/{user_id}",
            "patch",
            "Update role or status",
        ),
        (
            "/api/v1/admin/users/{user_id}",
            "delete",
            "Soft-delete or purge a user",
        ),
        (
            "/api/v1/admin/users/{user_id}/reset-password",
            "post",
            "Reset a password",
        ),
        ("/api/v1/admin/settings", "get", "Read feature flags"),
        ("/api/v1/admin/settings", "patch", "Update feature flags"),
        ("/api/v1/admin/audit-log", "get", "Audit log"),
        ("/api/v1/admin/stats", "get", "Counts and queue depth"),
        ("/api/v1/admin/storage", "get", "Disk usage"),
        ("/api/v1/admin/jobs", "get", "All jobs"),
        (
            "/api/v1/admin/library/scan",
            "post",
            "Reconcile disk with the database",
        ),
        (
            "/api/v1/admin/maintenance/cleanup-previews",
            "post",
            "Clean previews now",
        ),
        (
            "/api/v1/admin/maintenance/recheck-lossless",
            "post",
            "Global lossless re-check",
        ),
        (
            "/api/v1/admin/tracks/merge",
            "post",
            "Merge duplicate tracks",
        ),
        (
            "/api/v1/admin/spotify/sync-issues",
            "get",
            "All Spotify issues",
        ),
    ] {
        add(path, method, op(summary, "admin", true));
    }

    json!({
        "openapi": "3.1.0",
        "info": {
            "title": format!("{} API", cfg.server_name),
            "version": env!("CARGO_PKG_VERSION"),
            "description": "Sonzeer server API. Metadata is global; streaming requires entitlement.",
            "license": {"name": "MIT"}
        },
        "servers": [{"url": cfg.public_url}],
        "tags": [
            {"name": "system"}, {"name": "auth"}, {"name": "catalog"},
            {"name": "library"}, {"name": "playlists"}, {"name": "acquisition"},
            {"name": "previews"}, {"name": "lyrics"}, {"name": "jobs"}, {"name": "events"},
            {"name": "streaming"}, {"name": "spotify"}, {"name": "admin"}
        ],
        "components": {
            "securitySchemes": {
                "bearerAuth": {"type": "http", "scheme": "bearer", "bearerFormat": "JWT"}
            },
            "responses": {
                "Problem": {
                    "description": "RFC 9457 problem details",
                    "content": {"application/problem+json": {"schema": {"$ref": "#/components/schemas/Problem"}}}
                }
            },
            "schemas": {
                "Problem": {
                    "type": "object",
                    "required": ["type", "title", "status", "detail", "code"],
                    "properties": {
                        "type": {"type": "string"},
                        "title": {"type": "string"},
                        "status": {"type": "integer"},
                        "detail": {"type": "string"},
                        "instance": {"type": ["string", "null"]},
                        "code": {"type": "string",
                            "enum": ["invalid_credentials", "server_password_required", "registration_disabled",
                                     "account_disabled", "forbidden", "not_entitled", "track_not_found",
                                     "audio_not_ready", "preview_expired", "spotify_not_connected",
                                     "spotify_sync_failed", "rate_limited", "quota_exceeded", "maintenance_mode",
                                     "validation_error", "conflict", "internal_error"]},
                        "request_id": {"type": ["string", "null"]}
                    }
                },
                "User": {
                    "type": "object",
                    "properties": {
                        "id": {"type": "string", "format": "uuid"},
                        "username": {"type": "string"},
                        "display_name": {"type": "string"},
                        "email": {"type": ["string", "null"]},
                        "role": {"type": "string", "enum": ["user", "admin"]},
                        "is_active": {"type": "boolean"},
                        "created_at": {"type": "string", "format": "date-time"}
                    }
                },
                "TokenResponse": {
                    "type": "object",
                    "required": ["access_token", "refresh_token", "token_type", "expires_in", "user"],
                    "properties": {
                        "access_token": {"type": "string"},
                        "refresh_token": {"type": "string"},
                        "token_type": {"type": "string", "enum": ["Bearer"]},
                        "expires_in": {"type": "integer"},
                        "user": {"$ref": "#/components/schemas/User"}
                    }
                },
                "Track": {
                    "type": "object",
                    "properties": {
                        "id": {"type": "string", "format": "uuid"},
                        "title": {"type": "string"},
                        "artist_id": {"type": ["string", "null"], "format": "uuid"},
                        "artist": {"type": ["string", "null"]},
                        "album_id": {"type": ["string", "null"], "format": "uuid"},
                        "album": {"type": ["string", "null"]},
                        "duration_ms": {"type": ["integer", "null"]},
                        "isrc": {"type": ["string", "null"]},
                        "track_number": {"type": ["integer", "null"]},
                        "release_year": {"type": ["integer", "null"]},
                        "cover_url": {"type": ["string", "null"]},
                        "entitled": {"type": "boolean"},
                        "available": {"type": "boolean"},
                        "best_quality": {"type": ["string", "null"]},
                        "stream_url": {"type": ["string", "null"]},
                        "added_at": {"type": ["string", "null"], "format": "date-time"},
                        "is_favorite": {"type": "boolean"}
                    }
                },
                "TrackResolveRequest": {
                    "type": "object",
                    "required": ["title"],
                    "properties": {
                        "title": {"type": "string"},
                        "artist": {"type": "string"},
                        "album": {"type": "string"},
                        "duration": {"type": "number", "description": "Seconds"},
                        "isrc": {"type": "string"},
                        "deezer_id": {"type": ["integer", "null"]},
                        "cover": {"type": "string"},
                        "track_no": {"type": ["integer", "null"]},
                        "year": {"type": "string"}
                    }
                },
                "AudioVariant": {
                    "type": "object",
                    "properties": {
                        "id": {"type": "string", "format": "uuid"},
                        "quality_tier": {"type": "string", "enum": ["hires_lossless", "cd_lossless", "transcoded", "lossy"]},
                        "codec": {"type": "string"},
                        "bit_depth": {"type": ["integer", "null"]},
                        "sample_rate": {"type": ["integer", "null"]},
                        "bitrate_bps": {"type": ["integer", "null"]},
                        "size_bytes": {"type": "integer"},
                        "provenance": {"type": "string", "enum": ["lossless", "transcoded", "unknown"]},
                        "source": {"type": "string"},
                        "scope": {"type": "string", "enum": ["library", "preview"]},
                        "status": {"type": "string"}
                    }
                },
                "Job": {
                    "type": "object",
                    "properties": {
                        "id": {"type": "string", "format": "uuid"},
                        "kind": {"type": "string"},
                        "status": {"type": "string", "enum": ["queued", "running", "succeeded", "failed", "cancelled"]},
                        "payload": {"type": "object"},
                        "result": {"type": ["object", "null"]},
                        "progress": {"type": ["number", "null"]}
                    }
                },
                "JobEvent": {
                    "type": "object",
                    "properties": {
                        "id": {"type": "integer"},
                        "job_id": {"type": "string", "format": "uuid"},
                        "kind": {"type": "string"},
                        "state": {"type": "string"},
                        "phase": {"type": ["string", "null"]},
                        "progress": {"type": ["number", "null"]},
                        "message": {"type": "string"},
                        "track_id": {"type": ["string", "null"], "format": "uuid"},
                        "playlist_id": {"type": ["string", "null"], "format": "uuid"},
                        "data": {"type": "object"},
                        "created_at": {"type": "string", "format": "date-time"}
                    }
                },
                "LyricsResponse": {
                    "type": "object",
                    "required": ["track_id", "status", "synced"],
                    "properties": {
                        "track_id": {"type": "string", "format": "uuid"},
                        "status": {"type": "string",
                            "enum": ["available", "queued", "missing", "instrumental"]},
                        "synced": {"type": "boolean"},
                        "provider": {"type": ["string", "null"]},
                        "lrc": {"type": ["string", "null"]},
                        "plain": {"type": ["string", "null"]},
                        "score": {"type": ["number", "null"]},
                        "fetched_at": {"type": ["string", "null"], "format": "date-time"},
                        "job_id": {"type": ["string", "null"], "format": "uuid"}
                    }
                },
                "ListResponse": {
                    "type": "object",
                    "properties": {
                        "items": {"type": "array"},
                        "next_cursor": {"type": ["string", "null"]}
                    }
                }
            }
        },
        "paths": paths
    })
}

#[cfg(test)]
mod tests {
    use super::document;

    #[test]
    fn committed_contract_matches_the_router() {
        let mut cfg = crate::config::Config::from_env().expect("config");
        cfg.public_url = "http://localhost:8080".to_string();
        cfg.server_name = "Sonzeer".to_string();
        let mut generated = serde_json::to_string_pretty(&document(&cfg)).expect("serialize");
        generated.push('\n');
        let committed =
            std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/docs/openapi.json"))
                .expect("docs/openapi.json");
        assert_eq!(
            generated, committed,
            "docs/openapi.json drifted from document(); regenerate the snapshot"
        );
    }

    #[test]
    fn contract_documents_track_resolve() {
        let cfg = crate::config::Config::from_env().expect("config");
        let doc = document(&cfg);
        assert!(doc["paths"]["/api/v1/tracks/resolve"]["post"].is_object());
        let required = doc["components"]["schemas"]["TrackResolveRequest"]["required"]
            .as_array()
            .expect("required list");
        assert!(required.iter().any(|v| v == "title"));
        assert!(doc["components"]["schemas"]["Track"]["properties"]["id"].is_object());
    }
}
