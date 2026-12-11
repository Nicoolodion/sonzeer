# Sonzeer client

Desktop (Linux/Windows) and Android client for a Sonzeer server. Tauri 2 shell,
Svelte 5 (runes) UI, and a platform-independent Rust core that owns auth,
server-sent events, cover caching and playback.

## Stack

- **Shell**: Tauri 2.13 (WebKitGTK on Linux, WebView2 on Windows)
- **UI**: Svelte 5 + SvelteKit 2 (static SPA) + Vite 7 + Tailwind CSS 4
- **Data**: TanStack Query 6 for Svelte, with a per-profile IndexedDB cache
- **Audio**: Symphonia (FLAC/MP3/OGG) → optional rubato resample → cpal
- **OS integration**: souvlaki (MPRIS/SMTC), keyring (Secret Service/Credential
  Manager), deep links, opener, notifications

## Layout

```
client/
  core/                 platform-independent crate (auth, API, SSE, queue,
                        range source, decoder, output, covers, preferences)
  src-tauri/            Tauri shell, commands, state, keyring, media controls
  src/                  SvelteKit app
    lib/api/            typed client, errors, query keys, generated schema
    lib/stores/         runes stores mirrored from the Rust core
    lib/components/     primitives, music, layout, activity, admin
    routes/(auth)/      welcome, connect, login, register
    routes/(app)/       home, search, library, favorites, playlists, album,
                        artist, settings, admin
  scripts/              OpenAPI and version drift guards
```

## Commands

```sh
pnpm install
pnpm dev          # Vite dev server (UI only; Tauri commands unavailable)
pnpm tauri dev    # full desktop app
pnpm check        # svelte-check, strict TS
pnpm lint         # prettier + eslint
pnpm test         # vitest
pnpm build        # static SPA build
pnpm gen:api      # regenerate src/lib/api/schema.d.ts
pnpm sync:openapi # copy Server/docs/openapi.json and regenerate
pnpm sync:version # align package.json, tauri.conf.json and Cargo manifests

cd core && cargo test        # 56 core tests, including a real FLAC fixture
cd src-tauri && cargo clippy # needs WebKitGTK/GTK dev packages
```

If WebKitGTK is not installed, `DOCS_RS=1 cargo check` still type-checks the
Tauri crate against the installed Rust dependencies (it skips native probing).

## Security model

- **No credential ever reaches the webview.** The UI calls one generic
  `api_request` command plus a small set of domain commands. The Rust core adds
  the bearer token, retries once after a refresh and returns status + JSON.
- **Refresh is strictly single-flight.** All callers share one refresh mutex;
  a loser of the race reuses the winner's token. This matters because the
  server revokes the whole token family on reuse.
- **Secrets live in the OS keyring** under `profile:{id}:refresh_token` and
  `profile:{id}:instance_password`. If no keyring daemon is available, refresh
  tokens fall back to an atomic, mode-0600 `secrets.json` in the app config
  directory; the optional instance password is never written to disk.
- **Covers are fetched by Rust** (authenticated endpoints), resized, hashed and
  served to the webview through Tauri's asset protocol. The CSP allows only
  `asset:` and `http(s)://asset.localhost`.
- **Logs never include headers or tokens.** Request/response bodies are not
  logged at all; diagnostics expose paths, versions and the last SSE id only.

## Auth and profiles

1. `auth_connect` validates the server URL and instance password
   (`POST /api/v1/connect` returns `password_ok` in a 200 response).
2. `auth_login` / `auth_register` persist the refresh token, create a profile
   (`profiles.json`, mode 0600), and install the session in memory.
3. `auth_status` restores the active profile by refreshing its stored token.
   On `401` the UI routes to login but keeps the profile and its URL.
4. `POST /auth/password` bumps `token_version`; the client clears all sessions
   and emits `auth:expired`.
5. Switching profiles stops playback, stops the SSE stream, clears the query
   cache and builds a new engine for the new server. Audio never crosses
   servers.

## SSE

`GET /api/v1/events` is consumed by a dedicated async task. The byte-accurate
parser handles comments/heartbeats, multi-line data, CRLF and UTF-8 split across
chunks. Reconnects use exponential backoff, send `Last-Event-ID`, and persist the
cursor per profile (`sse-{profile}.id`). Events are re-emitted to the UI as
`api:event` and invalidate the matching TanStack caches. Playlist ids are read
from either the typed field or `data.playlist_id`.

## Playback

- `HttpRangeSource` implements Symphonia's synchronous `Read + Seek` over a
  dedicated fetcher thread with a bounded chunk window. `read` blocks the
  decoder thread only, never an async worker or the audio callback.
- The engine opens the default output device, prefers the track's native
  rate/channels and only resamples when the device rejects them.
- Position is reported to the UI at ~4 Hz and computed as decoded time minus
  buffered audio; OS media controls are updated at ~1 Hz (seek/pause are
  immediate). Volume ramps in the callback; the callback performs no
  allocation, locks or I/O.
- The queue (shuffle/repeat/manual next/prev/reorder) lives in
  `sonzeer_core::queue` and is persisted per profile. Launch restores paused at
  the saved position.
- Desktop media controls use MPRIS (Linux) and SMTC (Windows) through
  `souvlaki`: play/pause/next/previous/seek, live position, and cached cover
  artwork from the local cover cache. Windows passes the real window handle;
  Linux exposes `org.mpris.MediaPlayer2.sonzeer`. Android still uses the null
  media-controls backend; see “Next steps”.
- Bluetooth AVRCP buttons on Linux are bridged by BlueZ's `mpris-proxy`. The
  app always registers MPRIS; if earbuds do not control playback, enable the
  desktop's media integration or run `mpris-proxy` from `bluez-utils`.
- Previews stream from `/previews/{id}/stream` and are never scrobbled. Adding
  the track to a playlist promotes it; the UI then reloads the library stream
  at the same position.

## Lyrics

- The server exposes `GET /api/v1/tracks/{id}/lyrics` and a refresh endpoint.
  Fetches run as low-priority background jobs after audio becomes playable, so
  a song can be listened to before lyrics finish.
- Provider priority is synced LRC first, then embedded tags, then plain LRCLIB,
  then lyrics.ovh. Results (including `missing`/`instrumental`) are cached per
  track.
- The lyrics panel follows the active line, click-to-seeks to any timestamped
  line, auto-scrolls without fighting manual scrolling, and falls back to
  readable plain lyrics. `L` toggles it; `Esc` closes it.

## Server contract

Types are generated from `Server/docs/openapi.json`. Two server changes belong
to this client and are covered by tests:

- `POST /api/v1/tracks/resolve` turns a Deezer candidate (which has no
  `track_id`) into a catalog track, idempotently.
- `GET /me/library?sort=added_at|title|artist` applies favorites filtering in
  SQL before `LIMIT/OFFSET`; `added_at` ordering uses `user_library.added_at`.

`pnpm sync:openapi --check` fails CI when the vendored document or generated
types drift from the server.

## Known gaps / next steps

- Android: an APK is built by default in CI (debug without signing secrets,
  release when `ANDROID_KEYSTORE_*` are set). The Media3/ExoPlayer backend,
  Kotlin foreground service and Android MediaSession are still pending; audio
  currently uses the cpal backend and OS media controls are a no-op there. Set
  `ENABLE_ANDROID=false` to skip the APK job. `gen/android` is generated by
  `pnpm tauri android init`.
- Playlist drag-and-drop uses up/down controls; `svelte-dnd-action` is a drop-in
  later.
- Gapless/crossfade between tracks is not implemented in the engine.
- Playwright is wired for local use but no end-to-end spec ships yet.
- Cover-derived accents are cached in memory; they are recomputed from the
  resized PNG on first request after restart.
