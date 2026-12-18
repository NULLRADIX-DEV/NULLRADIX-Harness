-- Team templates with project overrides, and the "team by default" switch
CREATE TABLE team_templates (
  id            BLOB PRIMARY KEY CHECK (length(id) = 16),
  -- null is a global template
  project_id    BLOB REFERENCES projects (id) ON DELETE CASCADE,
  name          TEXT NOT NULL CHECK (length(name) BETWEEN 1 AND 40
                  AND name NOT GLOB '*[^a-z0-9-]*' AND name <> 'single'),
  is_default    INTEGER NOT NULL DEFAULT 0 CHECK (is_default IN (0, 1)),
  max_rounds    INTEGER NOT NULL DEFAULT 3 CHECK (max_rounds BETWEEN 1 AND 5),
  budget_cents  INTEGER CHECK (budget_cents IS NULL OR budget_cents > 0),
  budget_tokens INTEGER CHECK (budget_tokens IS NULL OR budget_tokens > 0),
  created_at    INTEGER NOT NULL,
  updated_at    INTEGER NOT NULL,
  version       INTEGER NOT NULL DEFAULT 1 CHECK (version >= 1)
) STRICT;

-- unique per scope; a null project is no value to the unique check of SQLite, so one index each
CREATE UNIQUE INDEX ux_team_templates_project_name ON team_templates (project_id, name)
  WHERE project_id IS NOT NULL;
CREATE UNIQUE INDEX ux_team_templates_global_name ON team_templates (name)
  WHERE project_id IS NULL;
CREATE UNIQUE INDEX ux_team_templates_project_default ON team_templates (project_id)
  WHERE project_id IS NOT NULL AND is_default = 1;
CREATE UNIQUE INDEX ux_team_templates_global_default ON team_templates (is_default)
  WHERE project_id IS NULL AND is_default = 1;

CREATE TABLE team_template_members (
  template_id  BLOB NOT NULL REFERENCES team_templates (id) ON DELETE CASCADE,
  role         TEXT NOT NULL CHECK (role IN ('orchestrator', 'builder', 'reviewer')),
  slot         INTEGER NOT NULL CHECK (slot BETWEEN 0 AND 3),
  -- the profile is deleted when the id is null while the name is set
  profile_id   BLOB REFERENCES dispatch_profiles (id) ON DELETE SET NULL,
  profile_name TEXT CHECK (profile_name IS NULL OR length(profile_name) BETWEEN 1 AND 60),
  focus        TEXT CHECK (focus IS NULL OR focus IN ('correctness', 'security', 'custom')),
  prompt       TEXT CHECK (prompt IS NULL OR length(prompt) BETWEEN 1 AND 20000),
  PRIMARY KEY (template_id, role, slot),
  CHECK (focus IS NULL OR role = 'reviewer'),
  CHECK (profile_id IS NULL OR profile_name IS NOT NULL)
) STRICT;

CREATE TABLE team_settings (
  -- null is the global row
  project_id BLOB REFERENCES projects (id) ON DELETE CASCADE,
  by_default INTEGER NOT NULL CHECK (by_default IN (0, 1)),
  updated_at INTEGER NOT NULL,
  version    INTEGER NOT NULL DEFAULT 1 CHECK (version >= 1)
) STRICT;

CREATE UNIQUE INDEX ux_team_settings_project ON team_settings (project_id)
  WHERE project_id IS NOT NULL;
CREATE UNIQUE INDEX ux_team_settings_global ON team_settings ((1))
  WHERE project_id IS NULL;

INSERT INTO team_settings (project_id, by_default, updated_at)
VALUES (NULL, 0, CAST(unixepoch('subsec') * 1000 AS INTEGER));

INSERT INTO team_templates (id, project_id, name, is_default, max_rounds, created_at, updated_at)
VALUES (x'019a0000000070008000000000000030', NULL, 'default', 1, 3,
        CAST(unixepoch('subsec') * 1000 AS INTEGER), CAST(unixepoch('subsec') * 1000 AS INTEGER));

-- the profile of the usual name; the seat follows the ticket when there is none
INSERT INTO team_template_members (template_id, role, slot, profile_id, profile_name, focus)
SELECT x'019a0000000070008000000000000030', seat.role, seat.slot, medium.id, medium.name, seat.focus
FROM (SELECT 'orchestrator' AS role, 0 AS slot, NULL AS focus
      UNION ALL SELECT 'reviewer', 0, 'correctness'
      UNION ALL SELECT 'reviewer', 1, 'security') AS seat
LEFT JOIN dispatch_profiles AS medium ON medium.name = 'medium';

INSERT INTO team_template_members (template_id, role, slot)
VALUES (x'019a0000000070008000000000000030', 'builder', 0),
       (x'019a0000000070008000000000000030', 'builder', 1);
