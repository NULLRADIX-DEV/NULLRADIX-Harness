-- The agent of profiles and runs, the fallback profile and the Codex settings
ALTER TABLE dispatch_profiles ADD COLUMN agent TEXT NOT NULL DEFAULT 'claude'
  CHECK (agent IN ('claude', 'codex'));
ALTER TABLE dispatch_profiles ADD COLUMN fallback_profile_id BLOB
  REFERENCES dispatch_profiles (id) ON DELETE SET NULL
  CHECK (fallback_profile_id IS NULL OR fallback_profile_id <> id);

-- `runs.agent` already holds the agent name of a ticket, so the kind of agent gets its own column
ALTER TABLE runs ADD COLUMN agent_kind TEXT NOT NULL DEFAULT 'claude'
  CHECK (agent_kind IN ('claude', 'codex'));
ALTER TABLE runs ADD COLUMN fallback_from TEXT
  CHECK (fallback_from IS NULL OR length(fallback_from) BETWEEN 1 AND 60);

ALTER TABLE dispatcher_settings ADD COLUMN codex_command TEXT NOT NULL DEFAULT 'codex'
  CHECK (length(codex_command) BETWEEN 1 AND 400);
ALTER TABLE dispatcher_settings ADD COLUMN codex_model TEXT DEFAULT 'default'
  CHECK (codex_model IS NULL OR length(codex_model) BETWEEN 1 AND 100);
ALTER TABLE dispatcher_settings ADD COLUMN codex_effort TEXT
  CHECK (codex_effort IS NULL OR length(codex_effort) BETWEEN 1 AND 20);
ALTER TABLE dispatcher_settings ADD COLUMN codex_extra_args TEXT NOT NULL DEFAULT '[]'
  CHECK (CASE WHEN json_valid(codex_extra_args)
              THEN json_type(codex_extra_args) = 'array' AND json_array_length(codex_extra_args) <= 50
              ELSE 0 END);
