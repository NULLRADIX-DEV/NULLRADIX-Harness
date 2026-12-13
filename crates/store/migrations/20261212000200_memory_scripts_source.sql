-- no-transaction
-- the scripts source kind (plans/v1/memory.md, Skills and scripts): memory_sources allows it
-- Rebuilds memory_sources (sqlite.org/lang_altertable.html) with foreign keys off so the entries
-- that point at a source keep their link; a rerun after a crash works on a finished table too.
PRAGMA foreign_keys = OFF;

BEGIN IMMEDIATE;

DROP TABLE IF EXISTS memory_sources_new;

CREATE TABLE memory_sources_new (
  id             BLOB PRIMARY KEY CHECK (length(id) = 16),
  kind           TEXT NOT NULL CHECK (kind IN ('claude-md', 'doc-repo', 'claude-memory', 'skills', 'scripts')),
  path           TEXT NOT NULL UNIQUE CHECK (length(path) BETWEEN 1 AND 4096),
  scope          TEXT NOT NULL CHECK (scope IN ('global', 'project', 'board')),
  project_id     BLOB REFERENCES projects (id) ON DELETE CASCADE,
  board_id       BLOB,
  last_synced_at INTEGER,
  last_error     TEXT CHECK (length(last_error) <= 2000),
  created_at     INTEGER NOT NULL,
  updated_at     INTEGER NOT NULL,
  version        INTEGER NOT NULL DEFAULT 1 CHECK (version >= 1),
  FOREIGN KEY (board_id, project_id) REFERENCES boards (id, project_id) ON DELETE CASCADE,
  CHECK ((scope = 'global' AND project_id IS NULL AND board_id IS NULL)
      OR (scope = 'project' AND project_id IS NOT NULL AND board_id IS NULL)
      OR (scope = 'board' AND project_id IS NOT NULL AND board_id IS NOT NULL))
) STRICT;

INSERT INTO memory_sources_new (
  id, kind, path, scope, project_id, board_id, last_synced_at, last_error, created_at, updated_at,
  version)
SELECT
  id, kind, path, scope, project_id, board_id, last_synced_at, last_error, created_at, updated_at,
  version
FROM memory_sources;

DROP TABLE memory_sources;

ALTER TABLE memory_sources_new RENAME TO memory_sources;

-- each overflows and aborts when a reference of its table dangles
SELECT abs(-9223372036854775807 - 1) FROM pragma_foreign_key_check('memory_sources') LIMIT 1;
SELECT abs(-9223372036854775807 - 1) FROM pragma_foreign_key_check('memory_entries') LIMIT 1;

COMMIT;

PRAGMA foreign_keys = ON;
