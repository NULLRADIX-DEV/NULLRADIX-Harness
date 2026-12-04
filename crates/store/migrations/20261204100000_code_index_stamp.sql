-- what the last complete run stood on; a start with nothing moved skips the walk
ALTER TABLE code_indexes ADD COLUMN stamp_fingerprint TEXT
  CHECK (length(stamp_fingerprint) BETWEEN 1 AND 300);
ALTER TABLE code_indexes ADD COLUMN stamp_extractors TEXT
  CHECK (length(stamp_extractors) BETWEEN 1 AND 300);

-- a build unaware of the columns saves the row without them; its stamp must not stand
CREATE TRIGGER code_indexes_stamp_stale AFTER UPDATE OF version ON code_indexes
WHEN new.stamp_fingerprint IS NOT NULL
  AND new.stamp_fingerprint IS old.stamp_fingerprint
  AND new.stamp_extractors IS old.stamp_extractors
BEGIN
  UPDATE code_indexes SET stamp_fingerprint = NULL, stamp_extractors = NULL WHERE id = new.id;
END;
