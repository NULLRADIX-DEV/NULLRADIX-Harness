-- When a ticket entered done, kept by triggers; a rebuilt tickets table needs them again.

ALTER TABLE tickets ADD COLUMN done_at INTEGER;

UPDATE tickets
SET done_at = coalesce(
  (SELECT max(a.at) FROM activity a
   WHERE a.ticket_id = tickets.id AND a.field = 'status' AND a.to_value = 'done'),
  updated_at)
WHERE status = 'done';

CREATE TRIGGER tickets_done_at_ai AFTER INSERT ON tickets
WHEN new.status = 'done'
BEGIN
  UPDATE tickets SET done_at = new.updated_at WHERE rid = new.rid;
END;

CREATE TRIGGER tickets_done_at_au AFTER UPDATE OF status ON tickets
WHEN (old.status = 'done') IS NOT (new.status = 'done')
BEGIN
  UPDATE tickets
  SET done_at = CASE WHEN new.status = 'done' THEN new.updated_at END
  WHERE rid = new.rid;
END;
