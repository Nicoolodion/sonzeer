# API reference

Base URL: `{SONZEER_PUBLIC_URL}/api/v1`. The authoritative, machine-readable
contract is [`openapi.json`](openapi.json), served live at
`GET /api/v1/openapi.json` (public by default; admin-only when
`SONZEER_OPENAPI_PUBLIC=false`).

Conventions:

- Bearer access token on everything except public/system/auth-entry endpoints.
- `X-Sonzeer-Server-Password` on `connect`, `register` and `login`.
- JSON responses are `snake_case`; ids are UUID strings; timestamps are RFC 3339.
- Errors are RFC 9457 problem details (`application/problem+json`) with a
  stable `code`.
- List endpoints return `{ "items": [...], "next_cursor": "..." }`.

## System

| Method | Path | Auth | Notes |
|---|---|---|---|
| GET | `/` | public | tiny status page (also at server root) |
| GET | `/health/live` | public | process liveness |
| GET | `/health/ready` | public | DB + storage + free space |
| GET | `/info` | public | name, version, flags |
| GET | `/openapi.json` | public/admin | this contract |
| GET | `/swagger-ui` | public | interactive viewer |
| GET | `/metrics` | public | Prometheus text when enabled |

## Auth

| Method | Path | Auth |
|---|---|---|
| POST | `/connect` | instance password |
| POST | `/auth/register` | instance password |
| POST | `/auth/login` | instance password |
| POST | `/auth/refresh` | refresh token |
| POST | `/auth/logout` | bearer |
| POST | `/auth/logout-all` | bearer |
| GET/PATCH | `/auth/me` | bearer |
| POST | `/auth/password` | bearer |
| GET | `/auth/sessions` | bearer |
| DELETE | `/auth/sessions/{session_id}` | bearer |

`POST /connect` returns `{server_name, version, registration_enabled,
spotify_enabled, password_ok}` and never fails on a wrong password so clients
can show a friendly screen. Login/register return `401 server_password_required`
when the instance header is missing or wrong.

Login/register/refresh return:

```json
{
  "access_token": "...",
  "refresh_token": "...",
  "token_type": "Bearer",
  "expires_in": 900,
  "user": {"id": "...", "username": "...", "display_name": "...", "role": "user", "is_active": true}
}
```

## Catalog

| Method | Path | Notes |
|---|---|---|
| GET | `/search?q=&type=tracks,albums,artists&limit=` | global metadata + `entitled`/`available` |
| GET | `/search/remote?q=&limit=` | Deezer candidates, no download and **no `track_id`** |
| POST | `/tracks/resolve` | register a remote candidate; body `{title, artist?, album?, duration?, isrc?, deezer_id?, cover?}` → `Track`. Idempotent; rate-limited like search |
| GET | `/artists?q=` | |
| GET | `/artists/{id}` | |
| GET | `/artists/{id}/albums` | |
| GET | `/artists/{id}/tracks` | |
| GET | `/artists/{id}/image` | image bytes |
| GET | `/albums?q=&artist_id=` | |
| GET | `/albums/{id}` | |
| GET | `/albums/{id}/tracks` | |
| GET | `/albums/{id}/cover` | image bytes |
| GET | `/tracks?q=&artist_id=&album_id=&has_audio=&entitled=&sort=` | `sort=relevance\|added_at\|title\|artist` |
| GET | `/tracks/{id}` | track + `audio` variants |
| GET | `/tracks/{id}/audio` | variants |
| GET | `/tracks/{id}/cover` | image bytes |
| POST | `/tracks/{id}/fetch` | entitlement required; deduped job |
| POST | `/tracks/{id}/preview` | create/reuse a 24h preview |
| POST | `/tracks/{id}/save` | add to `user_library` |
| DELETE | `/tracks/{id}/save` | remove from `user_library` |

A track carries `entitled`, `available`, `best_quality`, `cover_url`,
`stream_url` (only when entitled **and** available) and `is_favorite`.

## Library and history

| Method | Path |
|---|---|
| GET | `/me/library?q=&favorites=&limit=&cursor=&sort=` | `sort=added_at` (default), `title`, `artist`; filters apply before pagination |
| DELETE | `/me/library/{track_id}` |
| PUT/DELETE | `/me/favorites/{track_id}` |
| GET/POST/DELETE | `/me/history` |

History POST body: `{track_id, audio_file_id?, position_ms?, completed?}`.
Entitlement is required (admin bypass).

## Playlists

| Method | Path | Notes |
|---|---|---|
| GET/POST | `/playlists` | list own+public / create |
| GET/PATCH/DELETE | `/playlists/{id}` | detail includes `etag` |
| GET/POST | `/playlists/{id}/tracks` | ordered list / add tracks |
| DELETE | `/playlists/{id}/tracks/{track_id}` | |
| PUT | `/playlists/{id}/tracks/order` | `If-Match` + `{track_ids}` |
| POST | `/playlists/{id}/fetch` | fetch missing audio |
| POST | `/playlists/{id}/recheck-lossless` | upgrade transcoded |
| POST | `/playlists/{id}/sync` | pull Spotify changes |
| POST | `/playlists/{id}/sync/spotify` | push local order |
| GET | `/playlists/{id}/sync-issues` | unresolved issues |
| POST | `/playlists/{id}/sync-issues/{issue_id}/retry` | |
| GET | `/playlists/{id}/events` | SSE |

Add body: `{ "track_id": "..." }` or `{ "track_ids": ["..."] }`.
Adding is transactional: playlist row, `user_library` entitlement, preview
promotion and fetch enqueue all commit together. Missing audio is fetched
automatically; ready audio is never re-downloaded.

## Previews

| Method | Path | Notes |
|---|---|---|
| GET/POST | `/previews` | own active / create (`{track_id}`) |
| GET/DELETE | `/previews/{id}` | status/expiry / delete now |
| GET | `/previews/{id}/stream` | owner-only, expiry-checked |

Creation returns `{preview_id, track_id, status: "queued"|"ready",
expires_at, job_id}`. A preview of a track that already has a library variant
is `ready` immediately without downloading.

## Jobs and events

| Method | Path |
|---|---|
| GET | `/jobs?status=&kind=&limit=` |
| GET | `/jobs/{id}` |
| GET | `/jobs/{id}/events` (SSE, `Last-Event-ID`) |
| POST | `/jobs/{id}/cancel` |
| POST | `/jobs/{id}/retry` |
| GET | `/events` (user SSE) |

Job kinds: `import_spotify_playlist`, `sync_spotify_playlist`,
`push_spotify_playlist`, `fetch_audio`, `fetch_preview`, `promote_preview`,
`recheck_lossless`, `cleanup_previews`, `cleanup_job_events`,
`spotify_token_refresh`, `library_scan`, `noop`.

Event shape is documented in `CLIENT_INTEGRATION.md` §3.

## Streaming

| Method | Path | Notes |
|---|---|---|
| GET/HEAD | `/audio/{audio_file_id}/stream` | range/ETag |
| GET | `/tracks/{track_id}/stream?quality=` | `best` (default), `lossless`, `hires`, `cd`, or an audio id |
| POST | `/tracks/{track_id}/stream-token` | signed URL for `<audio>` |
| GET | `/audio/{audio_file_id}/download` | attachment |

Single byte ranges only; `If-Range`, `If-None-Match`, `If-Modified-Since`
supported. `ETag` is the BLAKE3 content hash.

## Spotify

| Method | Path |
|---|---|
| GET | `/spotify/status` |
| GET | `/spotify/connect` |
| GET | `/spotify/callback` (public) |
| DELETE | `/spotify` |
| GET | `/spotify/playlists` |
| GET | `/spotify/playlists/{spotify_playlist_id}/tracks` |
| POST | `/spotify/import` |

Import body: `{ "spotify_playlist_id": "...", "name": "optional" }` or
`{ "playlist_id": "<local uuid>" }` for an existing linked playlist.

## Admin

All require `role=admin`.

| Method | Path |
|---|---|
| GET/POST | `/admin/users` |
| GET/PATCH/DELETE | `/admin/users/{id}` (`?purge=true`) |
| POST | `/admin/users/{id}/reset-password` |
| GET/PATCH | `/admin/settings` |
| GET | `/admin/audit-log` |
| GET | `/admin/stats`, `/admin/storage`, `/admin/jobs` |
| POST | `/admin/library/scan` |
| POST | `/admin/maintenance/cleanup-previews` |
| POST | `/admin/maintenance/recheck-lossless` |
| POST | `/admin/tracks/merge` |
| GET | `/admin/spotify/sync-issues` |

Writable settings: `registration_enabled`, `max_users`,
`allow_lossy_fallback`, `preview_ttl_hours`, `fetch_concurrency`,
`recheck_schedule`, `maintenance_mode`.

`fetch_concurrency` is applied when the process starts; changing it later is
recorded and shown but workers keep their boot-time limit until restart.
`recheck_schedule` is reserved for the scheduled maintenance job.
