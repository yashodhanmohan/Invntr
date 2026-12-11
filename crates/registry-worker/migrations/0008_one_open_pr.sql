-- Issue 16: one open pull request per household, instrument and version, and closing returns
-- what a submission cost when no volunteer has worked on it yet.
--
-- 1. The database itself refuses a second open pull request for the same household, instrument and
--    version. `submit` looks first and answers 409; this index makes two submits at the same instant
--    unable to both get through.
-- 2. What each pull request cost its household, so a close can return exactly that and never
--    more. NULL means the pull request was opened before the registry kept this record; such a
--    pull request is never refunded automatically (nobody can say now what it was charged).
-- 3. What a close returned (NULL while open or when not closed by this rule; 0 when nothing was
--    returned), so a second close can say what happened the first time.
--
-- Before applying: this index cannot be created while such duplicates are open. Find them with
--   SELECT household, name, version, COUNT(*) AS open_prs, GROUP_CONCAT(id) AS ids
--   FROM prs WHERE state = 'open' GROUP BY household, name, version HAVING COUNT(*) > 1;
-- and close the extra ones through the API (`invntr registry close <id>`), then apply.

-- The index comes first: if existing duplicates make it fail, nothing else has been changed.
CREATE UNIQUE INDEX IF NOT EXISTS prs_one_open ON prs (household, name, version) WHERE state = 'open';

ALTER TABLE prs ADD COLUMN credits_charged INTEGER;
ALTER TABLE prs ADD COLUMN credits_returned INTEGER;
