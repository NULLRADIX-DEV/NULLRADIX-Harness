ALTER TABLE tickets ADD COLUMN title_folded TEXT;

CREATE INDEX ix_tickets_open_title ON tickets (board_id, title_folded)
  WHERE status NOT IN ('done', 'not-needed');

CREATE INDEX ix_tickets_unfolded_title ON tickets (title_folded)
  WHERE title_folded IS NULL;
