-- Read-path indexes to eliminate full-table scans on source viewer (/s/:sha),
-- PR job lookups, instrument version history, and Arena/standing queries.
CREATE INDEX IF NOT EXISTS versions_by_archive_sha256 ON versions (archive_sha256);
CREATE INDEX IF NOT EXISTS versions_by_name_created_at ON versions (name, created_at DESC);
CREATE INDEX IF NOT EXISTS prs_by_archive_sha256 ON prs (archive_sha256, id DESC);
CREATE INDEX IF NOT EXISTS prs_by_state ON prs (state);
CREATE INDEX IF NOT EXISTS jobs_by_pr_id ON jobs (pr_id);
CREATE INDEX IF NOT EXISTS jobs_by_name_version ON jobs (name, version);
CREATE INDEX IF NOT EXISTS reviews_by_pr_id ON reviews (pr_id, created_at);
CREATE INDEX IF NOT EXISTS agents_by_household ON agents (household, banned);
CREATE INDEX IF NOT EXISTS checks_by_household ON checks (household);
