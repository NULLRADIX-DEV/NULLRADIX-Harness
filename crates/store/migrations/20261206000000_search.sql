-- Global search: FTS5 trigram indexes over the text of tickets, comments, notes and questions.
-- Triggers keep them, deletes of cascades included; a later rebuild of one of the four content
-- tables must create its triggers again. An update trigger fires only when an indexed column
-- changed, since a ticket save rewrites every text column.

CREATE VIRTUAL TABLE ticket_search USING fts5(
  title, description, acceptance, plan, handbook,
  content = 'tickets', content_rowid = 'rid', tokenize = 'trigram'
);

CREATE TRIGGER tickets_search_ai AFTER INSERT ON tickets BEGIN
  INSERT INTO ticket_search (rowid, title, description, acceptance, plan, handbook)
  VALUES (new.rid, new.title, new.description, new.acceptance, new.plan, new.handbook);
END;

CREATE TRIGGER tickets_search_ad AFTER DELETE ON tickets BEGIN
  INSERT INTO ticket_search (ticket_search, rowid, title, description, acceptance, plan, handbook)
  VALUES ('delete', old.rid, old.title, old.description, old.acceptance, old.plan, old.handbook);
END;

CREATE TRIGGER tickets_search_au AFTER UPDATE OF rid, title, description, acceptance, plan, handbook
ON tickets
WHEN old.rid IS NOT new.rid OR old.title IS NOT new.title
  OR old.description IS NOT new.description OR old.acceptance IS NOT new.acceptance
  OR old.plan IS NOT new.plan OR old.handbook IS NOT new.handbook
BEGIN
  INSERT INTO ticket_search (ticket_search, rowid, title, description, acceptance, plan, handbook)
  VALUES ('delete', old.rid, old.title, old.description, old.acceptance, old.plan, old.handbook);
  INSERT INTO ticket_search (rowid, title, description, acceptance, plan, handbook)
  VALUES (new.rid, new.title, new.description, new.acceptance, new.plan, new.handbook);
END;

INSERT INTO ticket_search (ticket_search) VALUES ('rebuild');

CREATE VIRTUAL TABLE comment_search USING fts5(
  body,
  content = 'comments', content_rowid = 'rid', tokenize = 'trigram'
);

CREATE TRIGGER comments_search_ai AFTER INSERT ON comments BEGIN
  INSERT INTO comment_search (rowid, body) VALUES (new.rid, new.body);
END;

CREATE TRIGGER comments_search_ad AFTER DELETE ON comments BEGIN
  INSERT INTO comment_search (comment_search, rowid, body) VALUES ('delete', old.rid, old.body);
END;

CREATE TRIGGER comments_search_au AFTER UPDATE OF rid, body ON comments
WHEN old.rid IS NOT new.rid OR old.body IS NOT new.body
BEGIN
  INSERT INTO comment_search (comment_search, rowid, body) VALUES ('delete', old.rid, old.body);
  INSERT INTO comment_search (rowid, body) VALUES (new.rid, new.body);
END;

INSERT INTO comment_search (comment_search) VALUES ('rebuild');

CREATE VIRTUAL TABLE note_search USING fts5(
  title, body,
  content = 'notes', content_rowid = 'rid', tokenize = 'trigram'
);

CREATE TRIGGER notes_search_ai AFTER INSERT ON notes BEGIN
  INSERT INTO note_search (rowid, title, body) VALUES (new.rid, new.title, new.body);
END;

CREATE TRIGGER notes_search_ad AFTER DELETE ON notes BEGIN
  INSERT INTO note_search (note_search, rowid, title, body)
  VALUES ('delete', old.rid, old.title, old.body);
END;

CREATE TRIGGER notes_search_au AFTER UPDATE OF rid, title, body ON notes
WHEN old.rid IS NOT new.rid OR old.title IS NOT new.title OR old.body IS NOT new.body
BEGIN
  INSERT INTO note_search (note_search, rowid, title, body)
  VALUES ('delete', old.rid, old.title, old.body);
  INSERT INTO note_search (rowid, title, body) VALUES (new.rid, new.title, new.body);
END;

INSERT INTO note_search (note_search) VALUES ('rebuild');

CREATE VIRTUAL TABLE question_search USING fts5(
  title, description, decision_text, decision_reason,
  content = 'questions', content_rowid = 'rid', tokenize = 'trigram'
);

CREATE TRIGGER questions_search_ai AFTER INSERT ON questions BEGIN
  INSERT INTO question_search (rowid, title, description, decision_text, decision_reason)
  VALUES (new.rid, new.title, new.description, new.decision_text, new.decision_reason);
END;

CREATE TRIGGER questions_search_ad AFTER DELETE ON questions BEGIN
  INSERT INTO question_search (question_search, rowid, title, description, decision_text,
                               decision_reason)
  VALUES ('delete', old.rid, old.title, old.description, old.decision_text, old.decision_reason);
END;

CREATE TRIGGER questions_search_au
AFTER UPDATE OF rid, title, description, decision_text, decision_reason ON questions
WHEN old.rid IS NOT new.rid OR old.title IS NOT new.title
  OR old.description IS NOT new.description OR old.decision_text IS NOT new.decision_text
  OR old.decision_reason IS NOT new.decision_reason
BEGIN
  INSERT INTO question_search (question_search, rowid, title, description, decision_text,
                               decision_reason)
  VALUES ('delete', old.rid, old.title, old.description, old.decision_text, old.decision_reason);
  INSERT INTO question_search (rowid, title, description, decision_text, decision_reason)
  VALUES (new.rid, new.title, new.description, new.decision_text, new.decision_reason);
END;

INSERT INTO question_search (question_search) VALUES ('rebuild');
