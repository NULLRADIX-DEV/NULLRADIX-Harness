-- what the last complete run stood on; a start with nothing moved skips the walk
ALTER TABLE code_indexes ADD COLUMN stamp_fingerprint TEXT
  CHECK (length(stamp_fingerprint) BETWEEN 1 AND 300);
ALTER TABLE code_indexes ADD COLUMN stamp_extractors TEXT
  CHECK (length(stamp_extractors) BETWEEN 1 AND 300)
  CHECK ((stamp_extractors IS NULL) = (stamp_fingerprint IS NULL));
