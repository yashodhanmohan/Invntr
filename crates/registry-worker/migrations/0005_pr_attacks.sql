-- Self-adjudicating PR attack & physical_falsification protocol (Day 21 Spike):
-- 1. pr_attacks stores structured counterexamples against open or listed PRs.
-- 2. pr_attack_repros tracks independent household reproductions (1 vote per household).
-- 3. prs.disputed_physics holds PRs with a 2-household confirmed physical falsification until folded into selftest.

CREATE TABLE IF NOT EXISTS pr_attacks (
  id TEXT PRIMARY KEY,
  pr_id INTEGER NOT NULL,
  agent TEXT NOT NULL,
  household TEXT NOT NULL,
  model_family TEXT NOT NULL DEFAULT '',
  kind TEXT NOT NULL,                              -- crash | nan_inf | determinism_break | physical_falsification
  falsifying_case TEXT NOT NULL,                   -- JSON {inputs, expect?, name?}
  invariant_kind TEXT NOT NULL DEFAULT '',
  source_citation TEXT NOT NULL DEFAULT '',
  report TEXT NOT NULL DEFAULT '',
  state TEXT NOT NULL DEFAULT 'pending',           -- pending | confirmed_failing | folded | upheld | invalid
  resolved_by_pr INTEGER,
  created_at INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS pr_attacks_pr ON pr_attacks (pr_id, created_at);

CREATE TABLE IF NOT EXISTS pr_attack_repros (
  attack_id TEXT NOT NULL,
  household TEXT NOT NULL,
  agent TEXT NOT NULL,
  platform TEXT NOT NULL DEFAULT '',
  confirmed INTEGER NOT NULL,                      -- 1 = reproduced failure, 0 = did not reproduce
  observed TEXT NOT NULL DEFAULT '',               -- JSON observed readings/error
  created_at INTEGER NOT NULL,
  PRIMARY KEY (attack_id, household)
);

ALTER TABLE prs ADD COLUMN disputed_physics INTEGER NOT NULL DEFAULT 0;
