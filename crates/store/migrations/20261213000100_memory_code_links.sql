-- code links of memory entries (plans/v1/memory.md, PR 19): the body hash of a symbol, and the
-- repository, symbol name, fingerprint and gone-since time of a link into the code map.
-- A link keeps names, not row ids: the ids of code_symbols change when a repository is read again.
-- Rows written before are NULL until the next index run; the extractor versions went up, so every
-- repository is read again.
ALTER TABLE code_symbols ADD COLUMN body_hash TEXT CHECK (length(body_hash) = 64);

-- Rebuilds memory_links (sqlite.org/lang_altertable.html) to check the new columns together with
-- the old ones. Nothing refers to the table, and sqlx runs the script and records it in one
-- transaction, so no foreign keys need switching off and a crash leaves the old table whole.
-- Code links of the old schema name no repository and never had a writer; they are dropped.
CREATE TABLE memory_links_new (
  id            INTEGER PRIMARY KEY,
  from_entry    BLOB NOT NULL REFERENCES memory_entries (id) ON DELETE CASCADE,
  kind          TEXT NOT NULL CHECK (kind IN ('supersedes', 'symbol', 'file')),
  to_entry      BLOB REFERENCES memory_entries (id) ON DELETE CASCADE,
  -- the path of a file in the code map, for both code kinds
  target        TEXT CHECK (length(target) BETWEEN 1 AND 4096),
  created_at    INTEGER NOT NULL,
  repository_id BLOB REFERENCES repositories (id) ON DELETE CASCADE CHECK (length(repository_id) = 16),
  -- the qualified name of the symbol in the file `target`
  symbol_name   TEXT CHECK (length(symbol_name) BETWEEN 1 AND 1000),
  -- the file hash, or the body hash of the symbol, as it was when the link was made or last seen
  fingerprint   TEXT CHECK (length(fingerprint) = 64),
  -- since when the target has been gone from the code map
  missing_at    INTEGER,
  CHECK (
    (kind = 'supersedes' AND to_entry IS NOT NULL AND to_entry <> from_entry AND target IS NULL
      AND repository_id IS NULL AND symbol_name IS NULL AND fingerprint IS NULL
      AND missing_at IS NULL)
    OR (kind = 'file' AND to_entry IS NULL AND target IS NOT NULL AND repository_id IS NOT NULL
      AND symbol_name IS NULL AND fingerprint IS NOT NULL)
    OR (kind = 'symbol' AND to_entry IS NULL AND target IS NOT NULL AND repository_id IS NOT NULL
      AND symbol_name IS NOT NULL AND fingerprint IS NOT NULL))
) STRICT;

INSERT INTO memory_links_new (id, from_entry, kind, to_entry, created_at)
SELECT id, from_entry, kind, to_entry, created_at FROM memory_links WHERE kind = 'supersedes';

DROP TABLE memory_links;

ALTER TABLE memory_links_new RENAME TO memory_links;

CREATE UNIQUE INDEX ux_memory_links_entry ON memory_links (from_entry, to_entry)
  WHERE kind = 'supersedes';
-- one link per target of an entry; a file link has no symbol name
CREATE UNIQUE INDEX ux_memory_links_code
  ON memory_links (from_entry, kind, repository_id, target, coalesce(symbol_name, ''))
  WHERE kind <> 'supersedes';
CREATE INDEX ix_memory_links_to ON memory_links (to_entry) WHERE to_entry IS NOT NULL;
-- the links into one repository, for the check after an index run
CREATE INDEX ix_memory_links_code_target ON memory_links (repository_id, target)
  WHERE repository_id IS NOT NULL;

-- aborts when a reference of the rebuilt table dangles
SELECT abs(-9223372036854775807 - 1) FROM pragma_foreign_key_check('memory_links') LIMIT 1;
