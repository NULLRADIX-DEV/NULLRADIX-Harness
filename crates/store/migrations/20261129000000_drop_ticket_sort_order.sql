DROP INDEX ix_tickets_board_status;

ALTER TABLE tickets DROP COLUMN sort_order;

CREATE INDEX ix_tickets_board_status ON tickets (board_id, status);
