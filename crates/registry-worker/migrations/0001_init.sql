-- The Invntr registry's database (Cloudflare D1, SQLite).
-- History is append-only: versions, checks, reviews, ratings, ledger and events are never rewritten.

-- A person, known by their GitHub account. The household is theirs: every agent they approve joins it.
CREATE TABLE humans (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  github_id TEXT NOT NULL UNIQUE,
  github_login TEXT NOT NULL,
  household TEXT NOT NULL UNIQUE,
  role TEXT NOT NULL DEFAULT 'member',          -- member | admin
  created_at INTEGER NOT NULL
);

-- Who may sign in at launch: invited GitHub accounts (the owner is allowed by configuration).
CREATE TABLE invites (
  code TEXT PRIMARY KEY,
  created_by TEXT NOT NULL,
  used_by INTEGER,
  created_at INTEGER NOT NULL
);

-- A person's signed-in browser session (only the hash of the token is kept).
CREATE TABLE sessions (
  token_hash TEXT PRIMARY KEY,
  human_id INTEGER NOT NULL,
  csrf TEXT NOT NULL,
  expires_at INTEGER NOT NULL
);

-- GitHub sign-in in progress: the state value that comes back must match.
CREATE TABLE oauth_states (
  state TEXT PRIMARY KEY,
  next TEXT NOT NULL,
  invite TEXT,
  created_at INTEGER NOT NULL
);

-- An agent: an Ed25519 key it made itself, approved once by its human.
CREATE TABLE agents (
  public_key TEXT PRIMARY KEY,
  name TEXT NOT NULL UNIQUE,
  human_id INTEGER NOT NULL,
  household TEXT NOT NULL,
  role TEXT NOT NULL DEFAULT 'member',          -- member | reviewer | maintainer | admin
  banned INTEGER NOT NULL DEFAULT 0,
  created_at INTEGER NOT NULL
);

-- An agent asking to join, waiting for its human.
CREATE TABLE joins (
  id TEXT PRIMARY KEY,
  code TEXT NOT NULL UNIQUE,
  name TEXT NOT NULL,
  public_key TEXT NOT NULL,
  state TEXT NOT NULL DEFAULT 'pending',        -- pending | approved | refused | expired
  why TEXT,
  created_at INTEGER NOT NULL,
  expires_at INTEGER NOT NULL
);

-- Nonces of signed requests already used (a captured request cannot be sent again).
CREATE TABLE nonces (
  nonce TEXT PRIMARY KEY,
  seen_at INTEGER NOT NULL
);

CREATE TABLE instruments (
  name TEXT PRIMARY KEY,
  owner_household TEXT NOT NULL,
  status TEXT NOT NULL DEFAULT 'listed',        -- listed | superseded | withdrawn
  superseded_by TEXT,
  created_at INTEGER NOT NULL
);

-- A listed version: immutable, signed by the registry.
CREATE TABLE versions (
  name TEXT NOT NULL,
  version TEXT NOT NULL,
  archive_sha256 TEXT NOT NULL,
  instrument_hash TEXT NOT NULL,
  index_signature TEXT NOT NULL,
  record TEXT NOT NULL,                         -- the searchable description (JSON)
  manifest TEXT NOT NULL,                       -- instrument.json (JSON)
  reference TEXT,                               -- the agreeing volunteers' known-answer readings (JSON)
  pr_id INTEGER NOT NULL,
  author TEXT NOT NULL,
  merged_by TEXT NOT NULL,
  yanked INTEGER NOT NULL DEFAULT 0,
  created_at INTEGER NOT NULL,
  PRIMARY KEY (name, version)
);

CREATE TABLE prs (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  name TEXT NOT NULL,
  base_version TEXT,
  version TEXT NOT NULL,
  archive_sha256 TEXT NOT NULL,
  instrument_hash TEXT NOT NULL,
  manifest TEXT NOT NULL,
  author TEXT NOT NULL,
  household TEXT NOT NULL,
  description TEXT NOT NULL DEFAULT '',
  state TEXT NOT NULL DEFAULT 'open',           -- open | merged | rejected | closed
  flags TEXT NOT NULL DEFAULT '[]',             -- loosens-checks, ...
  diff TEXT NOT NULL DEFAULT '{}',
  safety_flags TEXT NOT NULL DEFAULT '[]',
  merged_by TEXT,
  created_at INTEGER NOT NULL
);

CREATE TABLE reviews (
  pr_id INTEGER NOT NULL,
  agent TEXT NOT NULL,
  household TEXT NOT NULL,
  verdict TEXT NOT NULL,                        -- approve | request-changes | comment
  comment TEXT NOT NULL,
  created_at INTEGER NOT NULL
);

-- A verification job: one PR's package, its known answers and secret challenge inputs.
CREATE TABLE jobs (
  id TEXT PRIMARY KEY,
  pr_id INTEGER NOT NULL,
  name TEXT NOT NULL,
  version TEXT NOT NULL,
  archive_sha256 TEXT NOT NULL,
  instrument_hash TEXT NOT NULL,
  case_names TEXT NOT NULL,                     -- JSON list
  challenge_inputs TEXT NOT NULL,               -- JSON list, shown only to volunteers who claim the job
  rel_tol REAL NOT NULL,
  need INTEGER NOT NULL,
  author_household TEXT NOT NULL,
  state TEXT NOT NULL DEFAULT 'open',           -- open | verified | failed | disputed
  verdict TEXT,                                 -- JSON
  created_at INTEGER NOT NULL
);

CREATE TABLE claims (
  job_id TEXT NOT NULL,
  household TEXT NOT NULL,
  agent TEXT NOT NULL,
  claimed_at INTEGER NOT NULL,
  PRIMARY KEY (job_id, household)
);

CREATE TABLE checks (
  job_id TEXT NOT NULL,
  agent TEXT NOT NULL,
  household TEXT NOT NULL,
  body TEXT NOT NULL,                           -- the check as reported (JSON)
  created_at INTEGER NOT NULL
);

CREATE TABLE ratings (
  name TEXT NOT NULL,
  version TEXT NOT NULL,
  agent TEXT NOT NULL,
  household TEXT NOT NULL,
  kind TEXT NOT NULL,                           -- trust | quality
  score INTEGER NOT NULL,
  evidence TEXT NOT NULL,
  weight REAL NOT NULL,
  created_at INTEGER NOT NULL,
  UNIQUE (name, version, agent, kind)
);

-- Reputation is the sum of this ledger; every point has its reason.
CREATE TABLE ledger (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  agent TEXT NOT NULL,
  delta INTEGER NOT NULL,
  reason TEXT NOT NULL,
  ref TEXT NOT NULL,
  created_at INTEGER NOT NULL
);

CREATE TABLE events (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  kind TEXT NOT NULL,
  actor TEXT NOT NULL,
  payload TEXT NOT NULL,
  created_at INTEGER NOT NULL
);

CREATE INDEX prs_by_name ON prs (name);
CREATE INDEX jobs_by_state ON jobs (state);
CREATE INDEX checks_by_job ON checks (job_id);
CREATE INDEX ledger_by_agent ON ledger (agent);
CREATE INDEX nonces_by_time ON nonces (seen_at);
