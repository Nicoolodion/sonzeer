-- Extensions used across the schema. Both are shipped by the official
-- postgres image and are safe to create idempotently.
CREATE EXTENSION IF NOT EXISTS citext;
CREATE EXTENSION IF NOT EXISTS pg_trgm;
