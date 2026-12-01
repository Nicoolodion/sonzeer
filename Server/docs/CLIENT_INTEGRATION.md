# Client integration guide

Everything a native (Rust desktop), mobile or web client needs to talk to a
Sonzeer server. The machine contract is [`openapi.json`](openapi.json); this
guide explains the flows and conventions behind it.

- Base path: `/api/v1`
- JSON: `snake_case`, UUID strings, RFC 3339 UTC timestamps
- Errors: `application/problem+json` with a stable `code`
- Auth: `Authorization: Bearer <access_token>`
- Instance gate: `X-Sonzeer-Server-Password: <server password>` on
  `connect`, `register`, `login` (and optionally `connect` probes)

## 1. Connect → login/register → refresh

```mermaid
sequenceDiagram
  participant C as Client
  participant S as Server
  C->>S: POST /api/v1/connect (X-Sonzeer-Server-Password)
  S-->>C: {server_name, version, registration_enabled, spotify_enabled, password_ok}
  alt login
    C->>S: POST /api/v1/auth/login {username, password}
  else register
    C->>S: POST /api/v1/auth/register {username, password, display_name?}
  end
  S-->>C: {access_token, refresh_token, token_type, expires_in, user}
  Note over C: store refresh token in OS keychain / secure storage
  C->>S: GET /api/v1/auth/me (Bearer)
```

`password_ok=false` in the connect response means the instance password header
was missing or wrong. The endpoint itself returns 200 so clients can show a
friendly "wrong server password" screen; login/register return
`401 server_password_required` when the header is absent or wrong.

Token rules:

- Access JWT: 15 minutes (`expires_in` seconds). Claims are opaque to clients.
- Refresh token: opaque, 60 days, rotated on every `POST /auth/refresh`.
- Reusing a **rotated** refresh token revokes the whole token family and
  returns `401 invalid_credentials`. Treat that as "log in again".
- Any password change, role change or account disable bumps the user's
  `token_version`, invalidating every access token immediately.
- `POST /auth/logout {refresh_token}` revokes that session;
  `POST /auth/logout-all` revokes every session and bumps `token_version`.

Never store the instance password in plaintext beyond the first connect; keep
only tokens. On a 401 from a normal endpoint, try one refresh, then log out.

## 2. Search, preview, add, fetch, stream

```mermaid
sequenceDiagram
  participant C as Client
  participant S as Server
  C->>S: GET /api/v1/search?q=...&type=tracks,albums,artists
  S-->>C: tracks (entitled/available flags), albums, artists
  C->>S: GET /api/v1/search/remote?q=...   (no track_id!)
  S-->>C: Deezer candidates
  C->>S: POST /api/v1/tracks/resolve {title, artist, album, duration, isrc, deezer_id}
  S-->>C: Track (track_id, entitled/available flags)
  C->>S: POST /api/v1/tracks/{id}/preview
  S-->>C: {preview_id, status:"queued", job_id, expires_at}
  Note over S: fetch_preview job: identity → slskd → verify → FLAC
  S-->>C: SSE /api/v1/events: audio.ready / preview.ready
  C->>S: GET /api/v1/previews/{id}  (or poll)
  S-->>C: {status:"ready", audio_file_id}
  C->>S: GET /api/v1/previews/{id}/stream (Range)
  C->>S: POST /api/v1/playlists/{id}/tracks {track_id}
  Note over S: transaction: playlist_tracks + user_library + promote preview
  S-->>C: {added:[track_id], job_ids:[promote_preview, ...]}
  C->>S: GET /api/v1/tracks/{id}/stream?quality=best
```

Key facts:

- **Remote results have no ids.** `GET /search/remote` returns Deezer metadata
  without a `track_id`, so a candidate cannot be previewed, saved or added
  directly. `POST /tracks/resolve` runs the same identity ladder as acquisition
  (ISRC → normalized title/artist/duration → insert) and returns the existing
  or newly created `Track`. It is idempotent and rate-limited with the search
  budget. Cover metadata is not uploaded; only the URL string is kept.
- **Search is global, streaming is private.** Search results carry
  `entitled` (in your `user_library`) and `available` (any ready library audio).
  `stream_url` is present only when both are true.
- **A preview is a 24h lease on full playback.** `status` is `queued` until the
  audio is ready, then `ready`. `GET /previews/{id}/stream` is owner-only and
  returns `410 preview_expired` after expiry. A queued preview stream returns
  `409 audio_not_ready`.
- **Adding to a playlist is the entitlement grant.** The playlist insert, the
  `user_library` upsert and preview promotion happen in one transaction, so a
  track you just added is immediately streamable. Do not call a separate
  "grant" endpoint.
- **Fetch is idempotent.** `POST /tracks/{id}/fetch` needs entitlement and
  returns `{job_id, status:"queued"|"already_queued"}`. A ready audio makes the
  job a no-op. Adding tracks to a playlist auto-enqueues fetches for missing
  audio; you rarely need to call this manually.
- **Jobs are durable.** Persist `job_id`; reconnect SSE with
  `Last-Event-ID` after a network drop. Progress is also visible via
  `GET /jobs/{id}`.

## 3. SSE

Three streams, all `text/event-stream`, all bearer-authenticated:

| Endpoint | Scope |
|---|---|
| `GET /api/v1/events` | all events for the current user |
| `GET /api/v1/jobs/{job_id}/events` | one job (owner/admin) |
| `GET /api/v1/playlists/{playlist_id}/events` | playlist import/fetch/promote |

Event format:

```text
event: job
id: 12345
data: {"id":12345,"job_id":"019...","kind":"fetch_audio","state":"running",
       "phase":"downloading","progress":42.5,"message":"peer 3 of 4 · 42%",
       "track_id":"019...","playlist_id":null,
       "data":{"source":"soulseek","bit_depth":24,"sample_rate":96000},
       "created_at":"2026-12-01T18:00:00Z"}

: keep-alive
```

- `id` is monotonic. Send `Last-Event-ID: <last id>` on reconnect; the server
  replays missed rows from `job_events` before switching to live events
  (deduplicated).
- `state` values: `queued`, `running`, `succeeded`, `failed`, `cancelled`.
- Phase names are provider-specific (`resolving`, `searching`, `downloading`,
  `verifying`, `filing`, `available`, `promoted`, `importing`, `matching`).
- Heartbeat comment every 15 s. Do not treat a comment as an event.
- Through nginx, buffering must be off (the sample config already does this).

## 4. Streaming and seeking

- `GET /api/v1/audio/{audio_file_id}/stream` — a specific variant.
- `GET /api/v1/tracks/{track_id}/stream?quality=best|lossless|hires|cd|<audio_file_id>`
  — server picks the variant. Quality ordering is
  `is_lossless DESC, bit_depth DESC, sample_rate DESC, bitrate DESC, oldest`.
- Both support `HEAD`, single byte ranges, `If-None-Match`, `If-Range`,
  `If-Modified-Since`.
- Responses: `200` with `Accept-Ranges: bytes` and `ETag` (BLAKE3 content
  hash), or `206` with `Content-Range`. Multi-range and invalid ranges return
  `416` with `Content-Range: bytes */<size>`.
- Never expect `Content-Disposition` on a stream; only
  `GET /audio/{id}/download` sets `attachment`.
- Entitlement is checked on every stream request (`user_library` row or admin).
  Previews are authorized by the preview owner and expiry instead.

Platform notes:

- **Web `<audio>` cannot set headers.** Use
  `POST /api/v1/tracks/{track_id}/stream-token` and load the returned
  `/api/v1/audio/{id}/stream?token=...` URL. Tokens are HMAC-signed, bound to
  the audio id and user, and expire in 15 minutes.
- **Desktop (Rust):** keep the refresh token in the OS keychain; use the Range
  API for seeking; cancel the request on track change.
- **Mobile:** pause SSE when backgrounded and resume with `Last-Event-ID`;
  keep previews to a small number because the active-preview quota is per user.

## 5. Playlists and Spotify

- `GET /playlists` returns own + public playlists; `GET /playlists/{id}`
  returns `etag`.
- Add/remove:
  `POST /playlists/{id}/tracks {track_ids:[...]}` and
  `DELETE /playlists/{id}/tracks/{track_id}`.
- Reorder: `PUT /playlists/{id}/tracks/order {track_ids:[...]}`. Send
  `If-Match: "<etag>"` to avoid lost updates; a mismatch is `409 conflict`.
  The body must contain exactly the current set of track ids.
- Spotify:
  - `GET /spotify/status` → `linked`, `display_name`, `scopes`.
  - `GET /spotify/connect` → `authorize_url` (open it in a browser/embedded
    view; the callback redirects to `SONZEER_SPOTIFY_SUCCESS_REDIRECT`).
  - `GET /spotify/playlists` and
    `GET /spotify/playlists/{id}/tracks` for discovery.
  - `POST /spotify/import {spotify_playlist_id}` creates a local playlist and
    an import job. Metadata import and audio fetching overlap.
  - `POST /playlists/{id}/sync` pulls changes without deleting local-only
    tracks; `POST /playlists/{id}/sync/spotify` pushes the local order.
  - A local add always succeeds even if Spotify matching fails; inspect
    `GET /playlists/{id}/sync-issues` and retry with
    `POST .../sync-issues/{issue_id}/retry`.

## 6. Errors, limits, pagination

Problem details:

```json
{
  "type": "https://sonzeer.local/problems/not-entitled",
  "title": "Forbidden",
  "status": 403,
  "detail": "Track is not in your library. Save it or add it to a playlist first.",
  "code": "not_entitled",
  "request_id": "019a..."
}
```

Stable codes: `invalid_credentials`, `server_password_required`,
`registration_disabled`, `account_disabled`, `forbidden`, `not_entitled`,
`track_not_found`, `audio_not_ready`, `preview_expired`,
`spotify_not_connected`, `spotify_sync_failed`, `rate_limited`,
`quota_exceeded`, `maintenance_mode`, `validation_error`, `conflict`, `internal_error`.

`429` includes `Retry-After` seconds. Limits currently enforced:

- auth: 10/min per IP and 5/min per username (login/register/refresh)
- authenticated API: 120/min per user
- search: 60/min per user
- preview creation: 10/hour per user, 20 active previews, storage floor

Pagination: `?limit=&cursor=` → `{ "items": [...], "next_cursor": "..." }`.
Treat the cursor as opaque; omit it for the first page. `next_cursor` is null
on the last page.

Auth header and `X-Sonzeer-Server-Password` must never appear in logs or
crash reports. Redact `Authorization`, cookies and tokens.
