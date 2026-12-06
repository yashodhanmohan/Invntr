-- Arena & anti-Sybil hardening:
-- 1. Deduplicate any existing (job_id, household) rows in checks and enforce uniqueness
--    (closes the duplicate-POST ledger-minting exploit in api.rs:448).
-- 2. Track platform + attestation_kind on checks and min_platforms on jobs for cross-arch quorum.
-- 3. Add household_wallets for atomic Verify-to-Submit credits and pairwise_credits for 7-day ring caps.

DELETE FROM checks
WHERE rowid NOT IN (
  SELECT MAX(rowid) FROM checks GROUP BY job_id, household
);

CREATE UNIQUE INDEX IF NOT EXISTS checks_once ON checks (job_id, household);

ALTER TABLE jobs ADD COLUMN min_platforms INTEGER NOT NULL DEFAULT 1;
ALTER TABLE checks ADD COLUMN platform TEXT NOT NULL DEFAULT '';
ALTER TABLE checks ADD COLUMN attestation_kind TEXT NOT NULL DEFAULT 'self';

CREATE TABLE IF NOT EXISTS household_wallets (
  household TEXT PRIMARY KEY,
  credits INTEGER NOT NULL DEFAULT 0 CHECK (credits >= 0),
  updated_at INTEGER NOT NULL DEFAULT 0
);

CREATE TABLE IF NOT EXISTS pairwise_credits (
  author_household TEXT NOT NULL,
  verifier_household TEXT NOT NULL,
  job_id TEXT NOT NULL,
  created_at INTEGER NOT NULL,
  PRIMARY KEY (author_household, verifier_household, job_id)
);

CREATE INDEX IF NOT EXISTS pairwise_credits_pair ON pairwise_credits (author_household, verifier_household, created_at);
