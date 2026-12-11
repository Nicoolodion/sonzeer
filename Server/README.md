# Sonzeer Server

Single Rust service (Axum + SQLx/PostgreSQL) that owns accounts, a shared music
catalog, private libraries, playlists, acquisition (slskd/Soulseek → free
sources → yt-dlp), 24-hour previews, quality-aware range streaming, Spotify
import/push and durable background jobs with SSE progress.

The client (desktop/mobile/web) is a separate project. Its contract is
[`docs/openapi.json`](docs/openapi.json) plus
[`docs/CLIENT_INTEGRATION.md`](docs/CLIENT_INTEGRATION.md).

## 5-minute quickstart (Docker Compose)

```bash
cd Server
cp .env.example .env
# edit .env: JWT secret, DB password, Soulseek password, instance password

# Generate an admin password hash and paste it into SONZEER_ADMIN_PASSWORD_HASH
docker compose run --rm server admin hash-password

docker compose up -d --build
curl -fsS http://localhost:8080/health/ready
```

Open <http://localhost:8080/> for the status page. The API lives under
`/api/v1`; the OpenAPI document is `/api/v1/openapi.json` (public by default)
and `/swagger-ui` is a small interactive viewer.

First login:

```bash
curl -sS http://localhost:8080/api/v1/connect \
  -H "X-Sonzeer-Server-Password: $SONZEER_SERVER_PASSWORD"

curl -sS http://localhost:8080/api/v1/auth/login \
  -H "Content-Type: application/json" \
  -H "X-Sonzeer-Server-Password: $SONZEER_SERVER_PASSWORD" \
  -d '{"username":"admin","password":"..."}'
```

## Local build

```bash
cargo build --release
cargo test --all
cargo clippy --all-targets -- -D warnings
cargo fmt --all -- --check

export SONZEER_DATABASE_URL=postgres://sonzeer:sonzeer@localhost/sonzeer
export SONZEER_JWT_SECRET=$(openssl rand -base64 48)
./target/release/sonzeer migrate
./target/release/sonzeer serve
```

## Commands

| Command | Purpose |
|---|---|
| `sonzeer serve --role all\|api\|worker` | API and/or worker pool |
| `sonzeer worker` | workers only |
| `sonzeer migrate` | apply migrations under a Postgres advisory lock |
| `sonzeer admin hash-password` | argon2id hash for env secrets |
| `sonzeer admin create --username admin` | provision an account from the CLI |
| `sonzeer doctor` | DB, storage, slskd, ffmpeg, yt-dlp, Spotify checks |
| `sonzeer openapi` | print the OpenAPI contract |

## How it fits together

```
client ──HTTPS/JSON+SSE──> nginx ──> Axum API ──> PostgreSQL
                                       │            (catalog, jobs, events)
                                       ├──> /data (music, previews, staging, covers)
                                       ├──> workers (same binary)
                                       │      ├── slskd  ──> Soulseek
                                       │      ├── yt-dlp
                                       │      ├── Deezer (metadata oracle)
                                       │      └── Spotify Web API
                                       └── LISTEN/NOTIFY ──> broadcast ──> SSE
```

- **Metadata is global, streaming is private.** One `tracks`/`albums`/`artists`
  catalog for dedupe; `user_library` is the entitlement gate.
- **Jobs are rows**, not memory. `SELECT … FOR UPDATE SKIP LOCKED`, leases,
  retries and per-track advisory locks survive crashes.
- **Storage keys are server-generated UUIDs**, never user titles.
- **Provenance is honest**: `provenance` (`lossless`/`transcoded`) is separate
  from `is_lossless` (the container). A FLAC built from opus is `transcoded`.
- **Lyrics are cache-first.** `track_lyrics` stores the best provider result
  (including `missing`/`instrumental`), so automatic lookups run once. A
  low-priority `fetch_lyrics` job starts after audio is playable; synced LRC
  wins over embedded tags, plain LRCLIB and lyrics.ovh.

## Acquisition behaviour (ported from the PoC)

1. ISRC-first identity resolution through Deezer.
2. Soulseek: query ladder `Artist Title` → `Title` → `Album Title` →
   `Artist Album`; 12 s first pass, 30 s escalation; composite terminal states
   (`startswith("Completed")`); `responseCount` for live progress; exact byte
   sizes; peer racing with stall/queue/speed cancellation.
3. Free tier: Jamendo and Internet Archive (scored, thresholded).
4. Lossy tier (config-gated): yt-dlp; always labelled `transcoded`.
5. Verify with ffprobe + full ffmpeg decode; reject duration drift
   > `SONZEER_MAX_DURATION_DRIFT_SEC`.
6. Normalize APE/WavPack/ALAC/AIFF/WAV to real FLAC; lossy sources become
   16-bit FLAC.
7. Tag and embed cover, move atomically into `music/`, insert `audio_files`.

The scoring algorithm and `fold()` normalization are pure functions with
fixtures ported from the PoC (`src/acquisition/scoring.rs`,
`src/acquisition/identity.rs`; 25 unit tests).

## Documentation

- [Architecture](docs/ARCHITECTURE.md)
- [API](docs/API.md) and the generated [OpenAPI contract](docs/openapi.json)
- [Client integration](docs/CLIENT_INTEGRATION.md)
- [Domain model](docs/DOMAIN_MODEL.md)
- [Operations](docs/OPERATIONS.md)
- [Security](docs/SECURITY.md)
- [ADR 0001: Rust/Axum/SQLx and the job queue](docs/ADR/0001-server-stack-and-jobs.md)

## Known v1 constraints

- Single API instance. The `pg_notify` event design already supports splitting
  API and workers; horizontal API fan-out is future work.
- No uploads, no on-the-fly transcoding, no HLS/DASH, no S3 (the `Storage`
  trait reserves the seam).
- SQLx queries are runtime-checked, so `.sqlx` offline metadata is not needed;
  DB integration tests need `SONZEER_TEST_DATABASE_URL` (not run in CI here).
- `cargo audit` and `docker compose` were not run in the implementation
  environment (no Docker or audit tool installed); CI runs them.
- Spotify import/push, yt-dlp and the Jamendo/Archive tiers are implemented
  against their documented APIs but could not be exercised live without
  credentials/tools. The Soulseek path was tested end-to-end against a mock
  slskd (search → race → download → verify → transcode → tag → promote).
