-- when an index run last found the target of a code link changed (plans/v1/memory.md, PR 19)
ALTER TABLE memory_links ADD COLUMN changed_at INTEGER
  CHECK (changed_at IS NULL OR kind <> 'supersedes');
