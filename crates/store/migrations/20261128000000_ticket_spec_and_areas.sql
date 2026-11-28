ALTER TABLE tickets
  ADD COLUMN spec TEXT CHECK (spec IS NULL OR length(spec) BETWEEN 1 AND 200);
ALTER TABLE tickets
  ADD COLUMN spec_task TEXT CHECK (spec_task IS NULL OR length(spec_task) BETWEEN 1 AND 20);
ALTER TABLE tickets
  ADD COLUMN touches TEXT NOT NULL DEFAULT '[]'
  CHECK (json_valid(touches) AND json_type(touches) = 'array');
ALTER TABLE tickets
  ADD COLUMN consumes TEXT NOT NULL DEFAULT '[]'
  CHECK (json_valid(consumes) AND json_type(consumes) = 'array');
ALTER TABLE tickets
  ADD COLUMN produces TEXT NOT NULL DEFAULT '[]'
  CHECK (json_valid(produces) AND json_type(produces) = 'array');
