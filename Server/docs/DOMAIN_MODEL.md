# Domain model

## Catalog vs library

- **Catalog** (`artists`, `albums`, `tracks`, `audio_files`) is global metadata
  plus every known audio variant. It powers search and dedupe.
- **Library** (`user_library`) is per-user entitlement. A track is streamable
  by a user only if `(user_id, track_id)` exists there (admins bypass).

Search returns catalog rows with `entitled` and `available` so a client can
show "in your library", "available from another user", or "fetchable".

## Identity and dedupe

`tracks.normalized_title` and `artists.normalized_name` are produced by
`fold()` (NFKD, strip combining marks, lowercase, drop bracketed segments and
feat/official/video/audio/lyrics/hd/hq tokens, collapse non-alphanumerics).
The same function is used for fuzzy scoring, so dedupe and matching never
diverge.

`match_or_create` runs under `pg_advisory_xact_lock(hashtextextended(key,0))`
and resolves in this order:

1. ISRC (globally unique when present)
2. normalized title + primary artist + duration within 6 s
3. normalized title + primary artist + album (when duration is unknown)
4. insert

On a match it backfills only empty fields (`COALESCE`), never overwriting
canonical data with weaker data. `tracks.spotify_id`, `deezer_id` and `isrc`
are unique where present.

## Audio variants

One track may have many files. Each row records:

- `content_hash` (BLAKE3), `codec`, `origin_container`
- `bit_depth`, `sample_rate`, `channels`, `bitrate_bps`, `duration_ms`
- `is_lossless` — the *container* decodes losslessly
- `provenance` — `lossless` | `transcoded` | `unknown` for the *source*
- `quality_tier` — `hires_lossless` | `cd_lossless` | `transcoded` | `lossy`
- `scope` — `library` or `preview`, `status` — `staging|ready|failed|deleted`

A FLAC built from opus has `is_lossless=true` and `provenance=transcoded`.
This distinction drives the `recheck_lossless` job (it selects
`provenance <> 'lossless'`) and honest UI reporting. Nothing deletes a
lower-quality variant when a better one arrives; streaming simply prefers the
best.

Quality ranking used by `quality=best`, playlist readiness and admin stats:

```
is_lossless DESC, bit_depth DESC NULLS LAST, sample_rate DESC NULLS LAST,
bitrate_bps DESC NULLS LAST, created_at ASC
```

## Previews

A preview is `{user, track, audio_file?, expires_at, promoted_at?}`.

1. `POST /tracks/{id}/preview` creates a row. If a library variant exists, the
   row points at it and is `ready` immediately. Otherwise `audio_file_id` is
   null while a `fetch_preview` job downloads a private file under
   `previews/`.
2. The owner streams it until `expires_at`.
3. Adding the track to a playlist, in the same transaction, sets
   `promoted_at`, upserts `user_library` and enqueues `promote_preview`. That
   job renames a preview-scope file into `music/` and flips `scope='library'`;
   if the preview pointed at an existing library variant, there is nothing to
   move.
4. `cleanup_previews` deletes expired rows and preview-scope files that no
   other preview references. Track metadata survives.

Quotas: `preview_ttl_hours` (server setting or env), max active previews per
user, a global free-space floor, and 10 creations per hour per user.

## Entitlement and history

- `user_library.added_via` records how the track arrived:
  `playlist|search|manual|preview|spotify_import`.
- `is_favorite` is a flag on the same row; favoriting an absent track saves it.
- Removing from the library does not delete audio, because another user may own
  it. Removing from a playlist does not revoke entitlement (saved-library
  semantics).
- `play_history` stores scrobbles with optional position/completed.

## Playlists

Playlists are local-first and optionally mirrored to Spotify.

- `position` uses gaps of 1000; new tracks append at `max+1000`.
- `(playlist_id, track_id)` is unique: adding twice is idempotent.
- `GET /playlists/{id}` returns an `etag` derived from the ordered
  `track_id:position` list. Reorder requires `If-Match`.
- `removed_on_spotify_at` marks tracks removed remotely during a pull; local
  rows are kept. A push replaces the remote order with the local one.

`spotify_sync_issues` records per-track failures (`track_not_found`,
`local_file`, `episode`, `unavailable`, `rate_limited`, `api_error`) so a local
add never fails because Spotify matching failed.

## Jobs

`jobs` is both queue and audit. States: `queued → running → succeeded|failed`,
with `cancelled` from either. Attempts and `max_attempts` control retries;
`run_after` holds backoff. `job_events` is the durable SSE log.

## Provenance and legality

The server stores what it actually is. It does not relabel lossy sources as
lossless, does not fabricate bit depth, and does not hide the source tier. The
operator is responsible for the legality of acquired content in their
jurisdiction.
