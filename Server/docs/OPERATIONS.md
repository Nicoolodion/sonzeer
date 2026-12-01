# Operations

## Compose topology

`docker-compose.yml` brings up:

- `db` — PostgreSQL 16, named volume, no public port, `pg_isready` healthcheck.
- `slskd` — Soulseek daemon. `/app` is `./data/slskd` on the host. The incoming
  Soulseek listen port is published; the web/API port stays on the bridge
  network.
- `server` — the Sonzeer binary, `./data:/data`, port 8080.
- optional `nginx` profile with the sample config.

Non-negotiables:

- Do **not** set `SLSKD_DOWNLOADS_DIR`/`SLSKD_INCOMPLETE_DIR` inside the slskd
  container. slskd validates explicit paths and exits 0 silently if they are
  missing. It auto-creates `$APP_DIR/downloads`.
- The server must look at the same files through its own mount:
  `SONZEER_SLSKD_DOWNLOADS_DIR=/data/slskd/downloads`.
- The server's `depends_on` for slskd uses `service_started`, never
  `service_healthy`; slskd being down must not prevent the API from starting.

## First boot

```bash
cp .env.example .env
# Set at minimum: POSTGRES_PASSWORD, SLSK_PASS, SONZEER_JWT_SECRET,
# SONZEER_ENCRYPTION_KEY (if Spotify), SONZEER_SERVER_PASSWORD or *_HASH.
docker compose run --rm server admin hash-password   # paste into .env
docker compose up -d --build
docker compose exec server sonzeer doctor
curl -fsS http://localhost:8080/health/ready
```

The env-provisioned admin is created on first boot if it does not exist and a
password hash is provided. An existing account is only promoted to `admin`.
`SONZEER_ADMIN_SYNC_PASSWORD=true` re-applies the env hash on every boot
(invalidates sessions); leave it off unless you need it.

## Migrations

Migrations are embedded in the binary and run under
`pg_advisory_lock(hashtextextended('sonzeer_migrations',0))`, so several
processes can start at once. They run on startup when
`SONZEER_AUTO_MIGRATE=true`, otherwise `sonzeer migrate` explicitly.

SQLx queries are runtime-checked, so no `.sqlx` offline metadata is required
and `cargo sqlx prepare` is not part of the build.

## Backups

Back up:

1. `pg_dump` of the database (catalog, entitlements, playlists, jobs, audit).
2. `/data/music` and `/data/covers` (content and cover files).
3. `.env` or your secret store (without it, encryption keys and the JWT secret
   are lost; encrypted Spotify tokens become unreadable).

Previews and staging are disposable. Restore order: database first, then
files, then start the server. `audio_files.storage_path` is a relative key
under `/data`, so restoring the same layout is enough.

## Upgrade

```bash
git pull
docker compose build --pull
docker compose up -d
docker compose exec server sonzeer doctor
```

Migrations run automatically if enabled. `yt-dlp` is baked into the image and
should be refreshed by rebuilding; keep a recent image tag in production.

## Disk

- Preview TTL: `preview_ttl_hours` (default 24) + `cleanup_previews` job.
- The storage floor `SONZEER_STORAGE_MIN_FREE_GB` blocks new previews when the
  disk is nearly full.
- Admin sees usage by scope at `GET /api/v1/admin/storage` and can run
  `POST /api/v1/admin/library/scan` to mark vanished files `deleted` and count
  orphan files (orphans are never deleted automatically).
- `audio_files` keeps lower-quality variants; remove them with SQL if you need
  space, after confirming no `quality` preference depends on them.

## Troubleshooting acquisition

1. `sonzeer doctor` — DB, storage, slskd login/state, reported download dir,
   ffmpeg/ffprobe, yt-dlp, Spotify config.
2. `GET /api/v1/admin/jobs?status=failed` — read `last_error` and `result.attempts`.
3. Job SSE / `GET /jobs/{id}/events` — the per-provider attempt log names the
   failure: "no Soulseek peer had it", "peers but no version scored high
   enough", "every download failed (queues/bans)", "decode failed", "duration
   drift", "web fallback found no confident match".
4. slskd issues:
   - 0 peers for every query → check the search timeout is **milliseconds**
     (`SONZEER_SEARCH_TIMEOUT_MS=12000`, not `12`), and slskd is logged in.
   - downloads succeed in slskd but the server never sees files → the reported
     downloads directory and `SONZEER_SLSKD_DOWNLOADS_DIR` disagree. `doctor`
     prints both.
   - transfers abort instantly → slskd rejected the `size`; the client sends
     the exact search-hit byte count.
5. Free tier returning junk is a scoring problem, not a download problem;
   `attempts.top` shows scores and reasons.
6. yt-dlp blocked ("Sign in to confirm you're not a bot") is expected on many
   datacenter IPs. Provide `SONZEER_YTDLP_COOKIES`/`SONZEER_YTDLP_PROXY` or
   disable the tier with `SONZEER_ALLOW_LOSSY=false`.

## nginx

Use `nginx/sonzeer.conf`. It sets `proxy_buffering off` (SSE and streaming),
one-hour read timeouts, forwards `Range`/`If-Range`, and keeps uploads at 1 MB.
If SSE events arrive in bursts instead of live, buffering is still on somewhere.

## Metrics and logs

- `SONZEER_LOG_FORMAT=json` for structured logs in production.
- `SONZEER_METRICS_ENABLED=true` exposes `/metrics` with user, catalog, audio
  and job-queue gauges.
- Each request has `X-Request-Id`; problem responses repeat it as
  `request_id`.
- Never log `Authorization`, `X-Sonzeer-Server-Password`, Spotify tokens or
  password hashes.

## Scaling notes

- Defaults: 8 workers, 4 concurrent fetches, 2 previews, 2 fetches per user.
- One slskd node handles one search at a time. Add nodes with
  `SONZEER_SLSKD_URLS`; the pool round-robins and nodes must not share a
  container (slskd reuses `listen_port` and binds HTTPS on `web.port + 1`).
- v1 runs a single API instance. Workers can be split with
  `sonzeer worker` later; PostgreSQL queues and `pg_notify` already support it.
