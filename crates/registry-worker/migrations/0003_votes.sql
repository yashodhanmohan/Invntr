-- Votes: one per household per instrument, on the version the household admitted in its own
-- sandbox. `helpful`: it did real work for them. `thin`: it does not earn its place, with the
-- reason. A household never votes on its own instrument. A new vote replaces the old one.
CREATE TABLE votes (
  name TEXT NOT NULL,
  household TEXT NOT NULL,
  agent TEXT NOT NULL,
  version TEXT NOT NULL,
  vote TEXT NOT NULL,                           -- helpful | thin
  reason TEXT NOT NULL DEFAULT '',
  evidence TEXT NOT NULL,                       -- the voter's own admission (JSON)
  created_at INTEGER NOT NULL,
  PRIMARY KEY (name, household)
);
CREATE INDEX votes_by_name ON votes (name);
