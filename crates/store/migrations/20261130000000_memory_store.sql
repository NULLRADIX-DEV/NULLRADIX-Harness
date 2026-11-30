-- files and folders the person syncs entries from
CREATE TABLE memory_sources (
  id             BLOB PRIMARY KEY CHECK (length(id) = 16),
  kind           TEXT NOT NULL CHECK (kind IN ('claude-md', 'doc-repo', 'claude-memory')),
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

CREATE TABLE memory_entries (
  -- rowid of the search index, never reused
  seq            INTEGER PRIMARY KEY AUTOINCREMENT,
  id             BLOB NOT NULL UNIQUE CHECK (length(id) = 16),
  scope          TEXT NOT NULL CHECK (scope IN ('global', 'project', 'board')),
  project_id     BLOB REFERENCES projects (id) ON DELETE CASCADE,
  board_id       BLOB,
  kind           TEXT NOT NULL
                 CHECK (kind IN ('rule', 'constraint', 'decision', 'knowledge', 'doc', 'experience')),
  state          TEXT NOT NULL CHECK (state IN ('proposed', 'active', 'rejected', 'archived')),
  title          TEXT NOT NULL CHECK (length(title) BETWEEN 1 AND 200),
  body           TEXT NOT NULL CHECK (length(CAST(body AS BLOB)) BETWEEN 1 AND 262144),
  -- sorted tags joined by single spaces
  tags           TEXT NOT NULL DEFAULT '' CHECK (length(tags) <= 1000),
  always         INTEGER NOT NULL DEFAULT 0 CHECK (always IN (0, 1)),
  origin         TEXT NOT NULL CHECK (origin IN ('person', 'agent', 'file', 'import')),
  proposed_by    TEXT CHECK (length(proposed_by) BETWEEN 1 AND 200),
  source_id      BLOB REFERENCES memory_sources (id) ON DELETE SET NULL,
  source_path    TEXT CHECK (length(source_path) BETWEEN 1 AND 4096),
  source_hash    TEXT CHECK (length(source_hash) = 64),
  valid_from     INTEGER,
  valid_until    INTEGER,
  decided_at     INTEGER,
  decision_note  TEXT CHECK (length(decision_note) BETWEEN 1 AND 1000),
  created_at     INTEGER NOT NULL,
  updated_at     INTEGER NOT NULL,
  version        INTEGER NOT NULL DEFAULT 1 CHECK (version >= 1),
  FOREIGN KEY (board_id, project_id) REFERENCES boards (id, project_id) ON DELETE CASCADE,
  CHECK ((scope = 'global' AND project_id IS NULL AND board_id IS NULL)
      OR (scope = 'project' AND project_id IS NOT NULL AND board_id IS NULL)
      OR (scope = 'board' AND project_id IS NOT NULL AND board_id IS NOT NULL)),
  CHECK (valid_from IS NULL OR valid_until IS NULL OR valid_from < valid_until)
) STRICT;

CREATE INDEX ix_memory_entries_state ON memory_entries (state, kind);
-- the unfiltered list goes newest change first
CREATE INDEX ix_memory_entries_updated ON memory_entries (updated_at DESC, seq DESC);
CREATE INDEX ix_memory_entries_proposer ON memory_entries (proposed_by) WHERE proposed_by IS NOT NULL;
CREATE INDEX ix_memory_entries_project ON memory_entries (project_id);
CREATE INDEX ix_memory_entries_board ON memory_entries (board_id, project_id);
CREATE INDEX ix_memory_entries_always ON memory_entries (always) WHERE always = 1;
CREATE UNIQUE INDEX ux_memory_entries_source ON memory_entries (source_id, source_path)
  WHERE source_id IS NOT NULL;

CREATE VIRTUAL TABLE memory_search USING fts5(
  title, body, tags,
  content = 'memory_entries', content_rowid = 'seq', tokenize = 'trigram'
);

CREATE TRIGGER memory_entries_ai AFTER INSERT ON memory_entries BEGIN
  INSERT INTO memory_search (rowid, title, body, tags)
  VALUES (new.seq, new.title, new.body, new.tags);
END;

CREATE TRIGGER memory_entries_ad AFTER DELETE ON memory_entries BEGIN
  INSERT INTO memory_search (memory_search, rowid, title, body, tags)
  VALUES ('delete', old.seq, old.title, old.body, old.tags);
END;

CREATE TRIGGER memory_entries_au AFTER UPDATE OF title, body, tags ON memory_entries BEGIN
  INSERT INTO memory_search (memory_search, rowid, title, body, tags)
  VALUES ('delete', old.seq, old.title, old.body, old.tags);
  INSERT INTO memory_search (rowid, title, body, tags)
  VALUES (new.seq, new.title, new.body, new.tags);
END;
