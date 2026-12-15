-- Ticket estimates, the estimator settings, the profile of each level and thinking per profile
CREATE TABLE ticket_estimates (
  ticket_id        BLOB PRIMARY KEY REFERENCES tickets (id) ON DELETE CASCADE,
  run_id           BLOB REFERENCES runs (id) ON DELETE SET NULL,
  plan_hash        TEXT NOT NULL CHECK (length(plan_hash) = 16),
  state            TEXT NOT NULL CHECK (state IN ('running', 'proposed', 'confirmed', 'failed', 'stale')),
  minutes          INTEGER CHECK (minutes BETWEEN 1 AND 480),
  proposed_level   TEXT CHECK (proposed_level IN ('light', 'medium', 'strong')),
  level            TEXT CHECK (level IN ('light', 'medium', 'strong')),
  proposed_mode    TEXT CHECK (proposed_mode IN ('single', 'team')),
  mode             TEXT CHECK (mode IN ('single', 'team')),
  reason           TEXT CHECK (length(reason) <= 500),
  split            TEXT CHECK (split IS NULL OR json_valid(split)),
  similar_count    INTEGER CHECK (similar_count >= 0),
  similar_minutes  INTEGER CHECK (similar_minutes >= 0),
  budget_minutes   INTEGER CHECK (budget_minutes > 0),
  source           TEXT CHECK (source IN ('model', 'label', 'person', 'fallback')),
  failure          TEXT,
  confirmed_by     TEXT,
  confirmed_at     INTEGER,
  over_budget_at   INTEGER,
  actual_minutes   INTEGER CHECK (actual_minutes >= 0),
  created_at       INTEGER NOT NULL,
  updated_at       INTEGER NOT NULL,
  version          INTEGER NOT NULL DEFAULT 1 CHECK (version >= 1)
) STRICT;

CREATE INDEX ix_estimates_similar ON ticket_estimates (level, updated_at DESC)
  WHERE actual_minutes IS NOT NULL;

-- existing projects keep asking for a confirmation
ALTER TABLE projects ADD COLUMN estimate_confirm INTEGER NOT NULL DEFAULT 1
  CHECK (estimate_confirm IN (0, 1));

ALTER TABLE dispatch_profiles ADD COLUMN thinking TEXT NOT NULL DEFAULT 'default'
  CHECK (thinking IN ('default', 'off'));

ALTER TABLE dispatcher_settings ADD COLUMN estimator_enabled INTEGER NOT NULL DEFAULT 1
  CHECK (estimator_enabled IN (0, 1));
ALTER TABLE dispatcher_settings ADD COLUMN estimator_agent TEXT NOT NULL DEFAULT 'claude'
  CHECK (estimator_agent IN ('claude', 'codex'));
ALTER TABLE dispatcher_settings ADD COLUMN estimator_model TEXT DEFAULT 'haiku'
  CHECK (estimator_model IS NULL OR length(estimator_model) BETWEEN 1 AND 100);
ALTER TABLE dispatcher_settings ADD COLUMN estimator_effort TEXT
  CHECK (estimator_effort IS NULL OR length(estimator_effort) BETWEEN 1 AND 20);
ALTER TABLE dispatcher_settings ADD COLUMN estimator_timeout_min INTEGER NOT NULL DEFAULT 3
  CHECK (estimator_timeout_min BETWEEN 1 AND 30);
ALTER TABLE dispatcher_settings ADD COLUMN estimator_wip INTEGER NOT NULL DEFAULT 2
  CHECK (estimator_wip BETWEEN 1 AND 5);
ALTER TABLE dispatcher_settings ADD COLUMN estimator_buffer_pct INTEGER NOT NULL DEFAULT 150
  CHECK (estimator_buffer_pct BETWEEN 100 AND 400);
ALTER TABLE dispatcher_settings ADD COLUMN estimator_similar_min INTEGER NOT NULL DEFAULT 5
  CHECK (estimator_similar_min BETWEEN 1 AND 50);

ALTER TABLE dispatcher_settings ADD COLUMN light_profile_id BLOB
  REFERENCES dispatch_profiles (id) ON DELETE SET NULL;
ALTER TABLE dispatcher_settings ADD COLUMN medium_profile_id BLOB
  REFERENCES dispatch_profiles (id) ON DELETE SET NULL;
ALTER TABLE dispatcher_settings ADD COLUMN strong_profile_id BLOB
  REFERENCES dispatch_profiles (id) ON DELETE SET NULL;

-- each level starts with the profile of the usual name, if there is one
UPDATE dispatcher_settings SET
  light_profile_id = (SELECT id FROM dispatch_profiles WHERE name = 'small'),
  medium_profile_id = (SELECT id FROM dispatch_profiles WHERE name = 'medium'),
  strong_profile_id = (SELECT id FROM dispatch_profiles WHERE name = 'large');
