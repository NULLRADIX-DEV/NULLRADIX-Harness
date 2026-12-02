-- one index per repository, built from the main checkout of the local runner
CREATE TABLE code_indexes (
  id             INTEGER PRIMARY KEY,
  repository_id  BLOB NOT NULL UNIQUE REFERENCES repositories (id) ON DELETE CASCADE
                 CHECK (length(repository_id) = 16),
  root           TEXT NOT NULL CHECK (length(root) BETWEEN 1 AND 1000),
  indexed_commit TEXT CHECK (length(indexed_commit) BETWEEN 4 AND 64),
  state          TEXT NOT NULL CHECK (state IN ('idle', 'indexing', 'failed')),
  last_error     TEXT CHECK (length(last_error) <= 2000),
  indexed_at     INTEGER,
  file_count     INTEGER NOT NULL DEFAULT 0 CHECK (file_count >= 0),
  symbol_count   INTEGER NOT NULL DEFAULT 0 CHECK (symbol_count >= 0),
  edge_count     INTEGER NOT NULL DEFAULT 0 CHECK (edge_count >= 0),
  skipped_count  INTEGER NOT NULL DEFAULT 0 CHECK (skipped_count >= 0),
  created_at     INTEGER NOT NULL,
  updated_at     INTEGER NOT NULL,
  version        INTEGER NOT NULL DEFAULT 1 CHECK (version >= 1)
) STRICT;

CREATE TABLE code_files (
  id       INTEGER PRIMARY KEY,
  index_id INTEGER NOT NULL REFERENCES code_indexes (id) ON DELETE CASCADE,
  path     TEXT NOT NULL CHECK (length(path) BETWEEN 1 AND 1000),
  language TEXT NOT NULL CHECK (length(language) BETWEEN 1 AND 40),
  hash     TEXT NOT NULL CHECK (length(hash) = 64),
  size     INTEGER NOT NULL CHECK (size >= 0),
  UNIQUE (index_id, path)
) STRICT;

-- ids are never handed out again: tools and notes hold them across reindexing
CREATE TABLE code_symbols (
  id             INTEGER PRIMARY KEY AUTOINCREMENT,
  file_id        INTEGER NOT NULL REFERENCES code_files (id) ON DELETE CASCADE,
  -- a file's symbols go with the file; a chain of cascades would stop at the trigger depth
  parent_id      INTEGER REFERENCES code_symbols (id) ON DELETE SET NULL,
  kind           TEXT NOT NULL CHECK (kind IN (
                   'module', 'namespace', 'class', 'struct', 'enum', 'trait', 'interface',
                   'function', 'method', 'type', 'const', 'impl')),
  name           TEXT NOT NULL CHECK (length(name) BETWEEN 1 AND 500),
  qualified_name TEXT NOT NULL CHECK (length(qualified_name) BETWEEN 1 AND 1000),
  start_line     INTEGER NOT NULL CHECK (start_line >= 1),
  end_line       INTEGER NOT NULL,
  signature      TEXT NOT NULL DEFAULT '' CHECK (length(signature) <= 300),
  doc            TEXT NOT NULL DEFAULT '' CHECK (length(doc) <= 300),
  CHECK (end_line >= start_line)
) STRICT;

CREATE INDEX ix_code_symbols_file ON code_symbols (file_id);
CREATE INDEX ix_code_symbols_parent ON code_symbols (parent_id) WHERE parent_id IS NOT NULL;

-- an edge keeps the name and path it was written with, so it can be matched again later
CREATE TABLE code_edges (
  id          INTEGER PRIMARY KEY,
  index_id    INTEGER NOT NULL REFERENCES code_indexes (id) ON DELETE CASCADE,
  from_symbol INTEGER NOT NULL REFERENCES code_symbols (id) ON DELETE CASCADE,
  to_symbol   INTEGER REFERENCES code_symbols (id) ON DELETE SET NULL,
  target_name TEXT NOT NULL CHECK (length(target_name) BETWEEN 1 AND 500),
  target_path TEXT CHECK (length(target_path) BETWEEN 1 AND 1000),
  kind        TEXT NOT NULL CHECK (kind IN ('imports', 'calls', 'extends', 'implements', 'uses-type')),
  line        INTEGER NOT NULL CHECK (line >= 1),
  -- only meaningful while to_symbol is set
  resolution  TEXT CHECK (resolution IN ('exact', 'by-name')),
  -- 0 is matched against the symbols; 1 leaves the repository; 2 is a method called on a
  -- receiver of unknown type, kept by its bare name and never matched
  match_mode  INTEGER NOT NULL DEFAULT 0 CHECK (match_mode IN (0, 1, 2))
) STRICT;

CREATE INDEX ix_code_edges_from ON code_edges (from_symbol, kind);
CREATE INDEX ix_code_edges_to ON code_edges (to_symbol, kind) WHERE to_symbol IS NOT NULL;
CREATE INDEX ix_code_edges_index ON code_edges (index_id);
CREATE INDEX ix_code_edges_open ON code_edges (index_id, id)
  WHERE to_symbol IS NULL AND match_mode = 0;
CREATE INDEX ix_code_edges_by_name ON code_edges (index_id, target_name) WHERE resolution = 'by-name';

CREATE VIRTUAL TABLE code_symbol_search USING fts5(
  name, qualified_name,
  content = 'code_symbols', content_rowid = 'id', tokenize = 'trigram'
);

CREATE TRIGGER code_symbols_ai AFTER INSERT ON code_symbols BEGIN
  INSERT INTO code_symbol_search (rowid, name, qualified_name)
  VALUES (new.id, new.name, new.qualified_name);
END;

CREATE TRIGGER code_symbols_ad AFTER DELETE ON code_symbols BEGIN
  INSERT INTO code_symbol_search (code_symbol_search, rowid, name, qualified_name)
  VALUES ('delete', old.id, old.name, old.qualified_name);
END;
