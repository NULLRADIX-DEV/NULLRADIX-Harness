-- pairs of entries the person marked as not duplicates (memory PR 18); the pair is stored once,
-- the smaller id first, and goes with either entry
CREATE TABLE IF NOT EXISTS memory_duplicate_dismissals (
  entry_a    BLOB NOT NULL REFERENCES memory_entries (id) ON DELETE CASCADE,
  entry_b    BLOB NOT NULL REFERENCES memory_entries (id) ON DELETE CASCADE,
  created_at INTEGER NOT NULL,
  PRIMARY KEY (entry_a, entry_b),
  CHECK (entry_a < entry_b)
) STRICT, WITHOUT ROWID;

CREATE INDEX IF NOT EXISTS ix_memory_duplicate_dismissals_b ON memory_duplicate_dismissals (entry_b);
