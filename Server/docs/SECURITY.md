# Security

## Threat model

Assets: user credentials, refresh tokens, Spotify tokens, the private library
entitlement set, and the instance password that gates account creation.

Adversaries considered: unauthenticated internet clients, authenticated users
trying to stream tracks they do not own, users probing admin endpoints, and
passive readers of logs/config files. The operator is trusted to run the host
and the slskd daemon.

## Authentication

- Passwords: Argon2id with per-password salt (`argon2` crate defaults).
- Access tokens: HS256 JWT, 15 min, claims `sub`, `role`, `token_version`,
  `exp`, `iat`, `jti`. Every request loads the user row and compares
  `token_version`, so disabling an account or changing a password takes effect
  immediately, not after token expiry.
- Refresh tokens: 32 random bytes, base64url, stored only as SHA-256 hashes.
  Rotated on every use. Presentation of a rotated token revokes the whole
  token family and forces re-login.
- Instance gate: `SONZEER_SERVER_PASSWORD` or its argon2 hash, compared in
  constant time, required on connect/register/login. It is never logged.
- Admin bootstrap: `SONZEER_ADMIN_USERNAME` + hash. Existing accounts are only
  promoted; passwords are not overwritten unless
  `SONZEER_ADMIN_SYNC_PASSWORD=true`.

## Secrets

- `SONZEER_JWT_SECRET` must be at least 32 bytes; a short value is a startup
  error. If unset, an ephemeral key is generated with a warning (tokens do not
  survive restarts).
- Spotify access/refresh tokens are encrypted with XChaCha20-Poly1305 using
  `SONZEER_ENCRYPTION_KEY` (exactly 32 bytes after base64 decode). A missing
  key with Spotify configured is a startup error. OAuth PKCE verifiers are
  encrypted the same way.
- Every secret supports a `<NAME>_FILE` companion for Docker secrets.
- Logs never include Authorization headers, the instance password, Spotify
  tokens, password hashes or Argon2 inputs. `Config`'s `Debug` implementation
  redacts the database URL.

## Authorization

- `user_library` is the only stream entitlement. Every stream handler re-checks
  it (admin bypass) — there is no cached "is entitled" decision that can go
  stale.
- Previews are authorized by owner + expiry; a preview stream never grants
  library entitlement.
- Playlist access: owner, public playlist, or admin. Mutations are owner/admin.
- Jobs: owner or admin. Admin routes use a dedicated extractor that rejects
  non-admins with `403 forbidden`.

## Rate limits and quotas

- Auth: 10/min per IP and 5/min per username; `429` with `Retry-After`.
- Authenticated API: 120/min per user (enforced in the auth extractor).
- Search: 60/min per user.
- Previews: 10/hour per user, max active previews per user, storage floor.
- Request bodies are limited to 1 MB; v1 has no uploads.

The limiter is in-process and keyed by user/IP. A future multi-instance
deployment should move it to a shared store.

## Injection and SSRF

- SQL: SQLx bound parameters only; no string-built queries from user input.
  Dynamic SQL is limited to static fragments with bound parameters.
- Paths: storage keys are server-generated UUIDs. There are no user-supplied
  path segments; `LocalStorage::absolute` also rejects `..` in debug builds.
- Cover fetching: only `https://` URLs without embedded credentials, every
  resolved address must be public (loopback, private, link-local, CGNAT and
  reserved ranges are rejected), redirects are not followed, the download is
  pinned to the validated address, the body is capped at 8 MB while streaming
  and only JPEG/PNG/WebP/GIF content types are accepted.
- Provider URLs are fixed hosts (Deezer, Spotify, archive.org, Jamendo,
  itunes). No arbitrary URL fetch endpoint exists.
- OAuth state is 32 random bytes, hashed at rest, single-use, 10 min TTL; PKCE
  S256 is used.

## Headers and transport

- The server sets `X-Content-Type-Options: nosniff`, `Referrer-Policy:
  no-referrer`, `X-Frame-Options: DENY`.
- HSTS is terminated at nginx. TLS certificates are the operator's
  responsibility.
- CORS is disabled unless `SONZEER_CORS_ALLOWED_ORIGINS` is set; credentials
  are not used (bearer tokens only).
- Streaming responses are `Cache-Control: private`; covers are public and
  content-addressed.

## Audit

`audit_log` records login success/failure, refresh-token reuse, logout,
password change, registration, Spotify link/unlink, admin user changes, admin
settings changes, password resets, track merges and maintenance actions, with
actor, target, IP and metadata. Audit inserts are best-effort and never break
the request.

## Reporting

Report vulnerabilities privately to the deployment operator. Do not include
tokens, passwords or user data in reports.
