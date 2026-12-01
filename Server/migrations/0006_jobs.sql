-- Durable background jobs and their event stream.

CREATE TABLE jobs (
    id                uuid PRIMARY KEY,
    kind              text NOT NULL,
    status            text NOT NULL DEFAULT 'queued'
                      CHECK (status IN ('queued', 'running', 'succeeded', 'failed', 'cancelled')),
    priority          smallint NOT NULL DEFAULT 100,
    payload           jsonb NOT NULL DEFAULT '{}'::jsonb,
    result            jsonb,
    attempts          integer NOT NULL DEFAULT 0,
    max_attempts      integer NOT NULL DEFAULT 3,
    run_after         timestamptz NOT NULL DEFAULT now(),
    locked_by         text,
    locked_at         timestamptz,
    lease_until       timestamptz,
    cancel_requested  boolean NOT NULL DEFAULT false,
    last_error        text,
    user_id           uuid REFERENCES users(id) ON DELETE SET NULL,
    created_at        timestamptz NOT NULL DEFAULT now(),
    updated_at        timestamptz NOT NULL DEFAULT now(),
    finished_at       timestamptz
);

CREATE INDEX jobs_queue_idx
    ON jobs (status, run_after, priority, created_at)
    WHERE status = 'queued';
CREATE INDEX jobs_user_idx ON jobs (user_id, created_at DESC);
CREATE INDEX jobs_kind_status_idx ON jobs (kind, status);
CREATE INDEX jobs_lease_idx ON jobs (status, lease_until) WHERE status = 'running';

CREATE TABLE job_events (
    id         bigserial PRIMARY KEY,
    job_id     uuid NOT NULL REFERENCES jobs(id) ON DELETE CASCADE,
    level      text NOT NULL DEFAULT 'info',
    state      text NOT NULL DEFAULT 'running',
    phase      text,
    progress   real,
    message    text NOT NULL DEFAULT '',
    data       jsonb NOT NULL DEFAULT '{}'::jsonb,
    created_at timestamptz NOT NULL DEFAULT now()
);

CREATE INDEX job_events_job_idx ON job_events (job_id, id);
CREATE INDEX job_events_created_idx ON job_events (created_at);
