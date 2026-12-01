# Architecture

## Shape

One binary with `--role api|worker|all`. API and workers share the database,
storage and event bus today; the seams already allow splitting processes.

```mermaid
flowchart LR
  C[Client] -->|HTTPS JSON + SSE| N[nginx]
  N --> A[Axum API]
  A --> P[(PostgreSQL)]
  A --> S[(/data)]
  A -->|LISTEN/NOTIFY| E[event bus]
  W[Workers] --> P
  W --> S
  W -->|REST| SL[slskd] --> SS[Soulseek]
  W -->|subprocess| YT[yt-dlp]
  W -->|REST| DZ[Deezer oracle]
  W -->|REST| SP[Spotify API]
  A -->|OAuth callback| SP
```

## Modules (`src/`)

| Module | Responsibility |
|---|---|
| `config` | env + `_FILE` secrets, validation, directory creation |
| `error` | RFC 9457 problem details, stable codes, request id |
| `app` | router, middleware (trace, CORS, body limit, headers, request id) |
| `auth` | argon2, JWT access, opaque refresh rotation/reuse detection, extractors |
| `users`/`admin` | user CRUD, feature flags, stats, maintenance, audit |
| `catalog` | fold/normalized keys, `match_or_create`, search, covers |
| `library` | `user_library` (entitlement), favorites, history |
| `playlists` | CRUD, ordering/ETag, transactional add, sync dispatch |
| `spotify` | OAuth+PKCE, encrypted tokens, import/pull, push, sync issues |
| `acquisition` | identity/oracle, scoring, providers, verification, pipeline |
| `jobs` | PostgreSQL queue, worker loop, durable events, SSE |
| `storage` | `Storage` trait + local UUID paths, range streaming |
| `previews` | creation, quotas, owner streaming, promotion |
| `streaming` | quality selection, range responses, signed URLs |
| `openapi` | generated contract |
| `web` | tiny status page |

## Data flow: acquisition

```mermaid
sequenceDiagram
  participant API
  participant Q as jobs
  participant W as worker
  participant P as providers
  participant V as verify
  participant DB
  participant FS
  API->>Q: enqueue(fetch_audio {track_id})
  W->>Q: claim (SKIP LOCKED, lease)
  W->>DB: load canonical track
  W->>P: Soulseek ladder (12s, 30s escalation)
  P-->>W: scored candidates
  W->>P: race ≤3 peers, cancel losers
  P-->>W: one file in staging
  W->>V: ffprobe + full decode + drift
  V-->>W: OK
  W->>V: transcode to real FLAC (if needed)
  W->>FS: atomic rename into music/ab/cd/uuid.flac
  W->>DB: insert audio_files, emit audio.ready
  W->>Q: complete(result)
```

Correctness rules:

- One search in flight per slskd node; parallelism lives in downloads.
- slskd terminal states are composite strings; match with
  `starts_with("Completed")`.
- `searchTimeout` is milliseconds.
- Transfer size must equal the search hit exactly.
- Duplicate enqueue → look up the existing transfer; `Succeeded` is a win.
- Peer race waits for a *success*; failures never cancel healthy peers.
- Download directory is snapshotted before enqueue; the new file is matched
  by size and name stem, never by "newest FLAC".
- Container losslessness and provenance are recorded separately.
- Files move into the final path with `rename` on the same `/data` volume.

## Jobs

- `jobs` is the queue; `job_events` is the durable log.
- Claim: `FOR UPDATE SKIP LOCKED`, priority then `run_after` then age.
- Lease: 15 min for acquisition, renewed every 30 s by a heartbeat task.
- Reaper: expired leases are requeued (attempts < max) or failed.
- Retry: exponential backoff with jitter; permanent job kinds do not retry.
- Cancellation: `cancel_requested` + a polling task cancels the
  `CancellationToken`; slskd transfers are deleted between phases.
- Events: insert into `job_events` and `pg_notify('sonzeer_events', json)`.
  The API runs `LISTEN` and republishes to a broadcast channel. SSE handlers
  subscribe first, then replay after `Last-Event-ID`, deduping by id.

## Entitlement

`user_library` is the only streaming entitlement. Playlist adds upsert it in
the same transaction as the playlist row. Previews are a separate lease on the
same bytes and are promoted (renamed, not re-downloaded) on add.

## Storage

Keys are UUID-based (`music/ab/cd/<uuid>.flac`, `previews/<user>/<id>.flac`,
`covers/ab/cd/<blake3>.jpg`, `staging/<job>/…`). There are no user-controlled
path segments, so no traversal surface and no rename churn on title edits.
`Storage` is a trait; a future S3 implementation only needs
`absolute/ensure_parent/promote/delete/exists/free_space`.

## Known gaps / future seams

- Single API instance. `pg_notify` makes an external event bus easy later.
- No uploads, HLS/DASH, server-side transcoding variants, or S3 in v1.
- SQLx queries are runtime-checked; integration tests need a live PostgreSQL.
