-- How often each version is installed, counted per UTC day. Counts only: no address, no agent,
-- no household, nothing that says who installed it.
--   n         installs the invntr client marked as installs (`x-invntr-intent: install`).
--   untagged  reads of the version by an invntr client too old to say why it read it (0.2.1 and
--             earlier): an install, or the download before `rate --trust` or `vote`.
CREATE TABLE IF NOT EXISTS installs (
  name TEXT NOT NULL,
  version TEXT NOT NULL,
  day INTEGER NOT NULL,                         -- days since 1970-01-01, UTC
  n INTEGER NOT NULL DEFAULT 0,
  untagged INTEGER NOT NULL DEFAULT 0,
  PRIMARY KEY (name, version, day)
);
CREATE INDEX IF NOT EXISTS installs_by_day ON installs (day);
