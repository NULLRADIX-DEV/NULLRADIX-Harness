import { useQuery } from '@tanstack/react-query';
import { useEffect, useRef, useState, type KeyboardEvent } from 'react';
import { cardsQuery, type Comment } from '../tickets/queries';
import { dayLabel } from './timeline';
import type { TicketActions } from './useTicketActions';
import { useNow } from '../../shared/lib/useNow';
import { MarkdownEditor, MarkdownView } from '../markdown/lazy';
import { Button } from '../../shared/ui/Button';
import { useUnsavedChanges } from '../settings/unsaved';

const TIME = new Intl.DateTimeFormat(undefined, { hour: '2-digit', minute: '2-digit' });
const FULL = new Intl.DateTimeFormat(undefined, { dateStyle: 'medium', timeStyle: 'medium' });

// Two letters for the avatar: the start of two words, else of the one, as "Florian" -> "FL".
export function initials(name: string): string {
  const words = name
    .trim()
    .split(/[\s._-]+/)
    .filter((word) => word !== '');
  const [first, second] = words;
  if (first === undefined) return '?';
  const letters = second === undefined ? first.slice(0, 2) : `${first[0] ?? ''}${second[0] ?? ''}`;
  return letters.toUpperCase();
}

// Markdown box with the send button below; Ctrl+Enter or Cmd+Enter sends, blank text never.
export function Composer({
  actions,
  boardId,
  autoFocus = false,
  onSent,
  onCancel,
}: {
  actions: TicketActions;
  boardId?: string | undefined;
  autoFocus?: boolean;
  // called after the comment is saved
  onSent?: () => void;
  // when given, a Cancel button closes the box
  onCancel?: () => void;
}) {
  const [body, setBody] = useState('');
  const [uploads, setUploads] = useState(0);
  const { data: tickets = [] } = useQuery({
    ...cardsQuery(boardId ?? ''),
    enabled: boardId !== undefined && body !== '',
  });
  const empty = body.trim() === '';
  useUnsavedChanges(!empty);

  function send() {
    if (empty || actions.busy || uploads > 0) return;
    void actions.comment(body).then((saved) => {
      if (!saved) return;
      setBody('');
      onSent?.();
    });
  }

  function onKeyDown(event: KeyboardEvent<HTMLTextAreaElement>) {
    if (event.key !== 'Enter' || !(event.ctrlKey || event.metaKey)) return;
    event.preventDefault();
    send();
  }

  return (
    <div className="db-composer">
      <div className="db-composer-box">
        <MarkdownEditor
          label="New comment"
          rows={3}
          placeholder="Write a comment"
          value={body}
          tickets={tickets}
          autoFocus={autoFocus}
          showPreview={body.trim() !== ''}
          onChange={setBody}
          onKeyDown={onKeyDown}
          onUploadsChange={setUploads}
        />
        <div className="db-composer-actions">
          <span className="muted">Ctrl+Enter</span>
          {onCancel && (
            <Button type="button" variant="ghost" className="small" onClick={onCancel}>
              Cancel
            </Button>
          )}
          <Button
            type="button"
            variant="primary"
            className="small"
            disabled={empty || actions.busy || uploads > 0}
            onClick={send}
          >
            Comment
          </Button>
        </div>
      </div>
    </div>
  );
}

// Comments of a ticket, newest first, under a box for a new one.
export function TicketComments({
  comments,
  actions,
  boardId,
  markedId = null,
}: {
  comments: readonly Comment[];
  actions: TicketActions;
  boardId?: string | undefined;
  // the comment a link points at: scrolled into view and marked
  markedId?: string | null;
}) {
  const now = useNow(false);
  const marked = useRef<HTMLLIElement>(null);
  const found = markedId !== null && comments.some((comment) => comment.id === markedId);
  useEffect(() => {
    if (found) marked.current?.scrollIntoView({ block: 'center' });
  }, [found, markedId]);
  return (
    <section className="db-comments" aria-label="Comments">
      <Composer actions={actions} boardId={boardId} />
      {comments.length === 0 ? (
        <p className="muted">No comments yet.</p>
      ) : (
        <ol className="db-comment-list">
          {[...comments].reverse().map((comment) => (
            <li
              key={comment.id}
              ref={comment.id === markedId ? marked : undefined}
              className={comment.id === markedId ? 'db-comment marked' : 'db-comment'}
              aria-current={comment.id === markedId ? 'true' : undefined}
            >
              <span className="db-avatar" aria-hidden="true">
                {initials(comment.authorName)}
              </span>
              <div className="db-comment-main">
                <div className="db-comment-head">
                  <strong>{comment.authorName}</strong>
                  {comment.authorKind !== 'human' && <span className="muted">agent</span>}
                  <time
                    className="tl-time"
                    dateTime={new Date(comment.createdAt).toISOString()}
                    title={FULL.format(comment.createdAt)}
                  >
                    {dayLabel(comment.createdAt, now)} {TIME.format(comment.createdAt)}
                  </time>
                </div>
                <div className="db-comment-body">
                  <MarkdownView source={comment.body} />
                </div>
              </div>
            </li>
          ))}
        </ol>
      )}
    </section>
  );
}
