-- no-transaction
-- rebuilds runs (sqlite.org/lang_altertable.html) with foreign keys off so no referencing row changes
PRAGMA foreign_keys = OFF;

BEGIN IMMEDIATE;

CREATE TABLE runs_new (
  id                BLOB PRIMARY KEY CHECK (length(id) = 16),
  label             TEXT NOT NULL CHECK (length(label) BETWEEN 1 AND 200),
  status            TEXT NOT NULL
                    CHECK (status IN ('starting', 'running', 'succeeded', 'failed', 'cancelled', 'timed-out', 'lost')),
  pid               INTEGER CHECK (pid > 0),
  exit_code         INTEGER,
  error             TEXT,
  created_at        INTEGER NOT NULL,
  started_at        INTEGER,
  finished_at       INTEGER,
  version           INTEGER NOT NULL DEFAULT 1 CHECK (version >= 1),
  kind              TEXT CHECK (kind IS NULL OR kind IN (
    'work', 'merge', 'research', 'plan', 'orchestrate', 'review', 'manage')),
  triggered_by      TEXT CHECK (triggered_by IS NULL OR triggered_by IN ('dispatcher', 'manual')),
  subject_key       TEXT CHECK (subject_key IS NULL OR length(subject_key) BETWEEN 1 AND 100),
  profile_id        BLOB REFERENCES dispatch_profiles (id) ON DELETE SET NULL,
  profile_name      TEXT,
  model             TEXT,
  effort            TEXT,
  max_turns         INTEGER CHECK (max_turns IS NULL OR max_turns > 0),
  timeout_minutes   INTEGER CHECK (timeout_minutes IS NULL OR timeout_minutes > 0),
  account_id        BLOB REFERENCES claude_accounts (id) ON DELETE SET NULL,
  config_hash       TEXT REFERENCES dispatch_config_versions (hash),
  cwd               TEXT,
  command_args      TEXT CHECK (command_args IS NULL OR json_valid(command_args)),
  prompt            TEXT,
  claude_session_id TEXT,
  outcome           TEXT CHECK (outcome IS NULL OR outcome IN (
    'done', 'review', 'human', 'abort', 'abort-final', 'blocked', 'question', 'pause-limit',
    'pause-claude-missing', 'setup-failed', 'taken', 'gone', 'other', 'merge-session', 'research', 'planned',
    'start-failed')),
  abort_category    TEXT CHECK (abort_category IS NULL OR abort_category IN (
    'timeout', 'max-turns', 'context', 'exit-code', 'claude-error', 'usage-limit', 'start-failed', 'vanished')),
  abort_reason      TEXT,
  num_turns         INTEGER,
  cost_usd          REAL,
  input_tokens      INTEGER,
  output_tokens     INTEGER,
  cache_read_tokens INTEGER,
  cache_write_tokens INTEGER,
  model_usage       TEXT CHECK (model_usage IS NULL OR json_valid(model_usage)),
  denied_count      INTEGER,
  agent             TEXT,
  agent_kind        TEXT NOT NULL DEFAULT 'claude' CHECK (agent_kind IN ('claude', 'codex')),
  fallback_from     TEXT CHECK (fallback_from IS NULL OR length(fallback_from) BETWEEN 1 AND 60)
) STRICT;

INSERT INTO runs_new (
  id, label, status, pid, exit_code, error, created_at, started_at, finished_at, version,
  kind, triggered_by, subject_key, profile_id, profile_name, model, effort, max_turns, timeout_minutes,
  account_id, config_hash, cwd, command_args, prompt, claude_session_id, outcome, abort_category,
  abort_reason, num_turns, cost_usd, input_tokens, output_tokens, cache_read_tokens, cache_write_tokens,
  model_usage, denied_count, agent, agent_kind, fallback_from)
SELECT
  id, label, status, pid, exit_code, error, created_at, started_at, finished_at, version,
  kind, triggered_by, subject_key, profile_id, profile_name, model, effort, max_turns, timeout_minutes,
  account_id, config_hash, cwd, command_args, prompt, claude_session_id, outcome, abort_category,
  abort_reason, num_turns, cost_usd, input_tokens, output_tokens, cache_read_tokens, cache_write_tokens,
  model_usage, denied_count, agent, agent_kind, fallback_from
FROM runs;

DROP TABLE runs;

ALTER TABLE runs_new RENAME TO runs;

CREATE INDEX ix_runs_created_at ON runs (created_at DESC);
CREATE INDEX ix_runs_active ON runs (status) WHERE status IN ('starting', 'running');
CREATE INDEX ix_runs_subject ON runs (subject_key, created_at DESC) WHERE subject_key IS NOT NULL;
CREATE INDEX ix_runs_config ON runs (config_hash) WHERE config_hash IS NOT NULL;
CREATE INDEX ix_runs_claude_session ON runs (claude_session_id) WHERE claude_session_id IS NOT NULL;
CREATE INDEX ix_runs_account_created ON runs (account_id, created_at) WHERE account_id IS NOT NULL;

-- overflows and aborts when a reference of the rebuilt table dangles
SELECT abs(-9223372036854775807 - 1) FROM pragma_foreign_key_check('runs') LIMIT 1;

CREATE TABLE teams (
  id               BLOB PRIMARY KEY CHECK (length(id) = 16),
  ticket_id        BLOB NOT NULL REFERENCES tickets (id) ON DELETE CASCADE,
  -- the table of templates comes with the second team migration
  template_id      BLOB CHECK (template_id IS NULL OR length(template_id) = 16),
  template         TEXT NOT NULL CHECK (json_valid(template)),
  origin           TEXT NOT NULL CHECK (origin IN ('dispatcher', 'person', 'goal')),
  state            TEXT NOT NULL CHECK (state IN (
    'splitting', 'building', 'integrating', 'checking', 'reviewing', 'waiting', 'held', 'blocked',
    'passed', 'stopped')),
  round            INTEGER NOT NULL DEFAULT 1 CHECK (round BETWEEN 1 AND 10),
  max_rounds       INTEGER NOT NULL DEFAULT 3 CHECK (max_rounds BETWEEN 1 AND 10),
  base_commit      TEXT CHECK (base_commit IS NULL OR length(base_commit) BETWEEN 1 AND 64),
  hold_reason      TEXT CHECK (hold_reason IS NULL OR length(hold_reason) <= 500),
  budget_cents     INTEGER CHECK (budget_cents IS NULL OR budget_cents > 0),
  budget_tokens    INTEGER CHECK (budget_tokens IS NULL OR budget_tokens > 0),
  budget_warned_at INTEGER,
  created_at       INTEGER NOT NULL,
  updated_at       INTEGER NOT NULL,
  finished_at      INTEGER,
  version          INTEGER NOT NULL DEFAULT 1 CHECK (version >= 1)
) STRICT;

-- one team per ticket at a time
CREATE UNIQUE INDEX ux_teams_active_ticket ON teams (ticket_id)
  WHERE state NOT IN ('passed', 'stopped');
CREATE INDEX ix_teams_ticket ON teams (ticket_id, created_at DESC);

CREATE TABLE team_parts (
  team_id  BLOB NOT NULL REFERENCES teams (id) ON DELETE CASCADE,
  round    INTEGER NOT NULL CHECK (round BETWEEN 1 AND 10),
  position INTEGER NOT NULL CHECK (position BETWEEN 0 AND 8),
  title    TEXT NOT NULL CHECK (length(title) BETWEEN 1 AND 200),
  brief    TEXT NOT NULL CHECK (length(brief) <= 8000),
  touches  TEXT NOT NULL DEFAULT '[]'
           CHECK (CASE WHEN json_valid(touches)
                       THEN json_type(touches) = 'array' AND json_array_length(touches) <= 400
                       ELSE 0 END),
  state    TEXT NOT NULL DEFAULT 'waiting'
           CHECK (state IN ('waiting', 'building', 'built', 'merged', 'failed')),
  branch   TEXT CHECK (branch IS NULL OR length(branch) BETWEEN 1 AND 300),
  tip      TEXT CHECK (tip IS NULL OR length(tip) BETWEEN 1 AND 64),
  attempts INTEGER NOT NULL DEFAULT 0 CHECK (attempts >= 0),
  version  INTEGER NOT NULL DEFAULT 1 CHECK (version >= 1),
  PRIMARY KEY (team_id, round, position)
) STRICT;

CREATE TABLE team_members (
  run_id      BLOB PRIMARY KEY REFERENCES runs (id) ON DELETE CASCADE,
  team_id     BLOB NOT NULL REFERENCES teams (id) ON DELETE CASCADE,
  role        TEXT NOT NULL CHECK (role IN ('orchestrator', 'builder', 'reviewer')),
  slot        INTEGER NOT NULL CHECK (slot BETWEEN 0 AND 3),
  part        INTEGER CHECK (part IS NULL OR part BETWEEN 0 AND 8),
  round       INTEGER NOT NULL CHECK (round BETWEEN 1 AND 10),
  step        TEXT NOT NULL CHECK (step IN ('split', 'build', 'fix', 'merge', 'review')),
  report      TEXT CHECK (report IS NULL OR json_valid(report)),
  reported_at INTEGER,
  settled_at  INTEGER
) STRICT;

CREATE INDEX ix_team_members_team ON team_members (team_id, round);

CREATE TABLE team_rounds (
  team_id       BLOB NOT NULL REFERENCES teams (id) ON DELETE CASCADE,
  round         INTEGER NOT NULL CHECK (round BETWEEN 1 AND 10),
  tip           TEXT CHECK (tip IS NULL OR length(tip) BETWEEN 1 AND 64),
  anchor_run_id BLOB REFERENCES runs (id) ON DELETE SET NULL,
  verdict       TEXT CHECK (verdict IS NULL OR verdict IN ('pass', 'changes', 'failed-checks')),
  PRIMARY KEY (team_id, round)
) STRICT;

CREATE TABLE team_messages (
  id          BLOB PRIMARY KEY CHECK (length(id) = 16),
  ticket_id   BLOB NOT NULL REFERENCES tickets (id) ON DELETE CASCADE,
  team_id     BLOB REFERENCES teams (id) ON DELETE SET NULL,
  seq         INTEGER NOT NULL CHECK (seq >= 1),
  author_kind TEXT NOT NULL CHECK (author_kind IN ('member', 'person', 'system')),
  run_id      BLOB REFERENCES runs (id) ON DELETE SET NULL,
  actor_id    BLOB REFERENCES actors (id) ON DELETE SET NULL,
  role        TEXT CHECK (role IS NULL OR role IN ('orchestrator', 'builder', 'reviewer')),
  to_role     TEXT CHECK (to_role IS NULL OR to_role IN ('orchestrator', 'builder', 'reviewer')),
  to_slot     INTEGER CHECK (to_slot IS NULL OR to_slot BETWEEN 0 AND 3),
  kind        TEXT NOT NULL CHECK (kind IN ('chat', 'finding', 'report', 'status')),
  body        TEXT NOT NULL CHECK (length(body) BETWEEN 1 AND 8000),
  data        TEXT CHECK (data IS NULL OR json_valid(data)),
  created_at  INTEGER NOT NULL,
  UNIQUE (ticket_id, seq)
) STRICT;

CREATE INDEX ix_team_messages_run ON team_messages (run_id) WHERE run_id IS NOT NULL;

COMMIT;

PRAGMA foreign_keys = ON;
