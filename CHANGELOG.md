# Changelog

All notable changes to Sonzeer are documented here. The release workflow
publishes the section matching the current `client/package.json` version as the
GitHub release body, so every release must add a `## [x.y.z]` section first.

## [0.5.3] - 2026-12-11

### Mobile

- Added safe-area handling so top controls no longer sit under the status bar
  or notch, and enlarged mobile touch targets.
- Reworked the mobile now-playing lyrics view: the lyrics button sits beside
  repeat, a compact cover/title/artist/duration header stays visible, and
  lyrics scroll beneath it while controls remain accessible.
- Added a live progress bar to the bottom mini player.
- Replaced the Library tab with Playlists; Library is pinned on the playlists
  page and `/library` still works.
- Android back now navigates through SPA history and exits only at the root.

### Playback and OS media

- Fixed pause/unpause getting stuck because `output_started` prevented the
  output stream from being resumed.
- Fixed desktop media commands being starved while playing: MPRIS/SMTC
  commands are now drained on every event-loop iteration instead of only on
  idle timeout.
- Improved desktop metadata/position/artwork updates and Windows SMTC artwork
  handling.
- Added an Android MediaSession with notification/lock-screen metadata,
  artwork, timeline updates and media-button control.
- Added regression tests for pause/resume and prefill behavior.

## [0.5.2] - 2026-12-11

### Fixed

- Startup volume now reaches the audio engine. The UI restored the saved
  slider value but the engine kept its own default until the slider moved.
- Seeking (including clicking a synced lyric line) now pauses and rebuilds the
  start buffer instead of playing a partial buffer and then dropping out for
  ~500 ms.
- Transcoded downloads no longer delete the freshly written `.conv.flac`
  before renaming it. MP3/other sources failed after verification with
  `No such file or directory (os error 2)` and retried until exhausted.
- Tracks no longer cut off their final buffered seconds at the end.

### Added

- Configurable 0–6 s track transition in Settings → Playback. The ending track
  fades out and the next fades in (Automix-style smooth fade, not beat
  matching). The setting is persisted and applied immediately.

## [0.5.1] - 2026-12-11

### Fixed

- The startup lyrics backfill no longer stampedes LRCLIB. Concurrent lyrics
  jobs are capped, LRCLIB requests are serialized through a process-wide
  1.1-second gate, `Retry-After` is honored, and rate-limited jobs get four
  spaced attempts instead of failing after two.
- This fixes the production startup pattern where eight workers hit LRCLIB at
  once and left a third of the library with no lyrics row.

## [0.5.0] - 2026-12-11

### Lyrics

- Added a durable lyrics pipeline on the server: `track_lyrics` cache,
  low-priority `fetch_lyrics` jobs, startup backfill, and per-track refresh.
- Lyrics are queued only after audio is playable, so a downloaded FLAC can be
  listened to while lyrics are fetched in the background.
- Provider order: synced LRC (embedded or LRCLIB), embedded plain text, plain
  LRCLIB, then lyrics.ovh. Matching uses normalized title/artist similarity
  and a 20-second duration gate.
- New endpoints: `GET /api/v1/tracks/{id}/lyrics`,
  `POST /api/v1/tracks/{id}/lyrics/refresh`, and admin
  `POST /api/v1/admin/lyrics/backfill`.
- Added a lyrics panel with active-line highlighting, click-to-seek (and play),
  smooth auto-scroll that yields to manual scrolling, plain-text fallback, and
  queued/missing/instrumental states. `L` toggles it, `Esc` closes it.
- Added the lyrics icon to the player bar and now-playing sheet.

### OS media integration

- Fixed Windows SMTC by passing the real window handle. Media keys and the
  system overlay were previously never initialized on Windows.
- Added artwork to MPRIS/SMTC using the local cover cache, refreshed when the
  UI first caches a track cover.
- Pausing no longer resets the OS timeline to zero; OS position now updates at
  ~1 Hz while the UI keeps its ~4 Hz updates.
- Media-key relative seek (±10 s) now works, and diagnostics show the active
  desktop media backend.

### Stability and performance

- Lyrics fetching is low priority and never blocks or fails audio acquisition.
- Negative lyrics results (`missing`, `instrumental`) are cached so automatic
  lookups run once.
- Lyrics LRC parsing and active-line lookup are memoized; polling stops on
  track change or panel close.
- Added migration `0008_lyrics.sql`.

### Upgrade

Run `sonzeer migrate` after upgrading the server.

## [0.4.0] - 2026-12-11

- Fixed the ffmpeg semaphore deadlock during transcode verification.
- Hardened job leases, cancellation, heartbeats, panic containment and reaping.
- Stopped gzip on audio responses and fixed preview/audio dedupe races.
- Streamed audio hashing, bounded yt-dlp, and added hot-path indexes.
- Fixed queue jump indices, favorite clobbering, accent races and SSE
  invalidation storms in the client.
- Added sleep timer, queue reorder/save-as-playlist and play history.
