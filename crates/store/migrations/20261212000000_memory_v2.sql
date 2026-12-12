-- no-transaction
-- memory v2 (plans/v1/memory.md, Extensions of 2026-12-02): the journal kind, the skills source kind,
-- more entry fields, version history, usage, search gaps and links; the project remote follows in
-- the next migration, which sqlx applies and records in one transaction.
-- Rebuilds memory_sources and memory_entries (sqlite.org/lang_altertable.html) with foreign keys off
-- so no referencing row changes; the search index keeps its rowids, since seq is copied.
-- sqlx records a no-transaction migration after the script's own COMMIT, so a crash in between
-- runs the script again: every step works on a finished database too. The rebuild then copies the
-- old columns only, and the new ones are still empty because the daemon writes none before the
-- migrations are done.
PRAGMA foreign_keys = OFF;

BEGIN IMMEDIATE;

DROP TABLE IF EXISTS memory_sources_new;

CREATE TABLE memory_sources_new (
  id             BLOB PRIMARY KEY CHECK (length(id) = 16),
  kind           TEXT NOT NULL CHECK (kind IN ('claude-md', 'doc-repo', 'claude-memory', 'skills')),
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

DROP TABLE IF EXISTS memory_entries_new;

CREATE TABLE memory_entries_new (
  -- rowid of the search index, never reused
  seq            INTEGER PRIMARY KEY AUTOINCREMENT,
  id             BLOB NOT NULL UNIQUE CHECK (length(id) = 16),
  scope          TEXT NOT NULL CHECK (scope IN ('global', 'project', 'board')),
  project_id     BLOB REFERENCES projects (id) ON DELETE CASCADE,
  board_id       BLOB,
  kind           TEXT NOT NULL
                 CHECK (kind IN (
                   'rule', 'constraint', 'decision', 'knowledge', 'doc', 'experience', 'journal')),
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
  -- Markdown, at most 4 KiB each
  why            TEXT CHECK (length(CAST(why AS BLOB)) BETWEEN 1 AND 4096),
  how_to_apply   TEXT CHECK (length(CAST(how_to_apply AS BLOB)) BETWEEN 1 AND 4096),
  -- the one line the compact index shows
  description    TEXT CHECK (length(description) BETWEEN 1 AND 300),
  review_at      INTEGER,
  -- `run:<id>`, `session:<id>` or `claude-session:<id>`
  origin_ref     TEXT CHECK (length(origin_ref) BETWEEN 1 AND 200),
  FOREIGN KEY (board_id, project_id) REFERENCES boards (id, project_id) ON DELETE CASCADE,
  CHECK ((scope = 'global' AND project_id IS NULL AND board_id IS NULL)
      OR (scope = 'project' AND project_id IS NOT NULL AND board_id IS NULL)
      OR (scope = 'board' AND project_id IS NOT NULL AND board_id IS NOT NULL)),
  CHECK (valid_from IS NULL OR valid_until IS NULL OR valid_from < valid_until)
) STRICT;

INSERT INTO memory_entries_new (
  seq, id, scope, project_id, board_id, kind, state, title, body, tags, always, origin, proposed_by,
  source_id, source_path, source_hash, valid_from, valid_until, decided_at, decision_note,
  created_at, updated_at, version)
SELECT
  seq, id, scope, project_id, board_id, kind, state, title, body, tags, always, origin, proposed_by,
  source_id, source_path, source_hash, valid_from, valid_until, decided_at, decision_note,
  created_at, updated_at, version
FROM memory_entries;

-- seqs are never reused: carry the counter over, also when the newest entries are gone
DELETE FROM sqlite_sequence WHERE name = 'memory_entries_new';
INSERT INTO sqlite_sequence (name, seq)
SELECT 'memory_entries_new', seq FROM sqlite_sequence WHERE name = 'memory_entries';

DROP TABLE memory_entries;

ALTER TABLE memory_entries_new RENAME TO memory_entries;

CREATE INDEX ix_memory_entries_state ON memory_entries (state, kind);
-- the unfiltered list goes newest change first
CREATE INDEX ix_memory_entries_updated ON memory_entries (updated_at DESC, seq DESC);
CREATE INDEX ix_memory_entries_proposer ON memory_entries (proposed_by) WHERE proposed_by IS NOT NULL;
CREATE INDEX ix_memory_entries_project ON memory_entries (project_id);
CREATE INDEX ix_memory_entries_board ON memory_entries (board_id, project_id);
CREATE INDEX ix_memory_entries_always ON memory_entries (always) WHERE always = 1;
CREATE UNIQUE INDEX ux_memory_entries_source ON memory_entries (source_id, source_path)
  WHERE source_id IS NOT NULL;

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

-- the old state of an entry before each change; pruned after 90 days or beyond 50 versions
CREATE TABLE IF NOT EXISTS memory_versions (
  entry_id   BLOB NOT NULL REFERENCES memory_entries (id) ON DELETE CASCADE,
  version    INTEGER NOT NULL CHECK (version >= 1),
  state_json TEXT NOT NULL CHECK (json_valid(state_json)),
  by_kind    TEXT NOT NULL CHECK (by_kind IN ('person', 'agent', 'session')),
  by_id      TEXT CHECK (length(by_id) BETWEEN 1 AND 200),
  created_at INTEGER NOT NULL,
  PRIMARY KEY (entry_id, version),
  CHECK ((by_kind = 'person' AND by_id IS NULL) OR (by_kind <> 'person' AND by_id IS NOT NULL))
) STRICT;

-- the age cut of the pruning; the primary key serves the count cut per entry
CREATE INDEX IF NOT EXISTS ix_memory_versions_created ON memory_versions (created_at);

CREATE TABLE IF NOT EXISTS memory_usage (
  entry_id     BLOB PRIMARY KEY REFERENCES memory_entries (id) ON DELETE CASCADE,
  count        INTEGER NOT NULL DEFAULT 0 CHECK (count >= 0),
  last_used_at INTEGER NOT NULL
) STRICT;

-- searches without a hit
CREATE TABLE IF NOT EXISTS memory_search_gaps (
  query        TEXT NOT NULL CHECK (length(query) BETWEEN 1 AND 500),
  scope        TEXT NOT NULL CHECK (length(scope) BETWEEN 1 AND 200),
  count        INTEGER NOT NULL DEFAULT 1 CHECK (count >= 1),
  last_seen_at INTEGER NOT NULL,
  PRIMARY KEY (query, scope)
) STRICT;

CREATE INDEX IF NOT EXISTS ix_memory_search_gaps_seen ON memory_search_gaps (last_seen_at DESC);

-- an entry replaces another, or points at a symbol or a file of the code map
CREATE TABLE IF NOT EXISTS memory_links (
  id         INTEGER PRIMARY KEY,
  from_entry BLOB NOT NULL REFERENCES memory_entries (id) ON DELETE CASCADE,
  kind       TEXT NOT NULL CHECK (kind IN ('supersedes', 'symbol', 'file')),
  to_entry   BLOB REFERENCES memory_entries (id) ON DELETE CASCADE,
  target     TEXT CHECK (length(target) BETWEEN 1 AND 4096),
  created_at INTEGER NOT NULL,
  CHECK ((kind = 'supersedes' AND to_entry IS NOT NULL AND target IS NULL AND to_entry <> from_entry)
      OR (kind <> 'supersedes' AND to_entry IS NULL AND target IS NOT NULL))
) STRICT;

CREATE UNIQUE INDEX IF NOT EXISTS ux_memory_links_entry ON memory_links (from_entry, to_entry)
  WHERE kind = 'supersedes';
CREATE UNIQUE INDEX IF NOT EXISTS ux_memory_links_code ON memory_links (from_entry, kind, target)
  WHERE kind <> 'supersedes';
CREATE INDEX IF NOT EXISTS ix_memory_links_to ON memory_links (to_entry) WHERE to_entry IS NOT NULL;
-- the entries that point at a symbol or file, for the code map to mark them
CREATE INDEX IF NOT EXISTS ix_memory_links_target ON memory_links (kind, target) WHERE target IS NOT NULL;

-- each overflows and aborts when a reference of its table dangles; other tables cannot block this
SELECT abs(-9223372036854775807 - 1) FROM pragma_foreign_key_check('memory_sources') LIMIT 1;
SELECT abs(-9223372036854775807 - 1) FROM pragma_foreign_key_check('memory_entries') LIMIT 1;
SELECT abs(-9223372036854775807 - 1) FROM pragma_foreign_key_check('memory_versions') LIMIT 1;
SELECT abs(-9223372036854775807 - 1) FROM pragma_foreign_key_check('memory_usage') LIMIT 1;
SELECT abs(-9223372036854775807 - 1) FROM pragma_foreign_key_check('memory_links') LIMIT 1;

COMMIT;

PRAGMA foreign_keys = ON;
