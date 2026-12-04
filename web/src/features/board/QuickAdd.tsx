import { useEffect, useId, useRef, useState, type FocusEvent, type KeyboardEvent } from 'react';
import { fieldErrors } from '../../shared/api/fieldErrors';
import { FieldError } from '../../shared/ui/FormError';
import { withAuto } from '../tickets/autoLabel';
import { COLUMN_LABELS } from '../tickets/labels';
import { useCreateTicket, type Column, type Ticket, type TicketStatus } from '../tickets/queries';
import type { Board } from '../boards/queries';
import { createProblem } from './messages';
import { LABELS_UNREADABLE, useReadAutoLabels } from './useAutoLabels';

// Done and not-needed need acceptance or a person; waiting follows from dependencies, and a ticket
// in a run column has a run, so a new one is never created there.
const CREATABLE: ReadonlySet<Column> = new Set(['backlog', 'planned']);

export function canQuickAdd(column: Column): column is Column & TicketStatus {
  return CREATABLE.has(column);
}

// A one-line composer at the top of a column; Enter creates and keeps the line for the next one.
export function QuickAdd({
  board,
  column,
  onClose,
  onMore,
  onCreated,
}: {
  board: Board;
  column: Column & TicketStatus;
  onClose: () => void;
  onMore: (title: string) => void;
  onCreated: (ticket: Ticket) => void;
}) {
  const [title, setTitle] = useState('');
  const input = useRef<HTMLInputElement>(null);
  const create = useCreateTicket();
  const readLabels = useReadAutoLabels();
  const [reading, setReading] = useState(false);
  const [unreadable, setUnreadable] = useState(false);
  const errorId = useId();
  const name = COLUMN_LABELS[column];
  const message = unreadable
    ? LABELS_UNREADABLE
    : create.error === null
      ? undefined
      : (fieldErrors(create.error)['title'] ?? createProblem(create.error) ?? undefined);

  useEffect(() => {
    input.current?.focus();
  }, []);

  // A new ticket is Manual; under some configurations that is a label, so they are read first.
  async function submit() {
    const text = title.trim();
    if (text === '' || create.isPending || reading) return;
    setUnreadable(false);
    setReading(true);
    let labels: string[];
    try {
      labels = withAuto([], false, await readLabels());
    } catch {
      setUnreadable(true);
      return;
    } finally {
      setReading(false);
    }
    create.mutate(
      {
        projectId: board.projectId,
        boardId: board.id,
        input: { title: text, status: column, ...(labels.length > 0 ? { labels } : {}) },
      },
      {
        onSuccess: (ticket) => {
          setTitle('');
          onCreated(ticket);
          input.current?.focus();
        },
      },
    );
  }

  function onKeyDown(event: KeyboardEvent<HTMLInputElement>) {
    if (event.key === 'Escape') {
      event.preventDefault();
      event.stopPropagation();
      onClose();
    } else if (event.key === 'Enter' && !event.nativeEvent.isComposing) {
      event.preventDefault();
      if (event.shiftKey) onMore(title.trim());
      else void submit();
    }
  }

  function onBlur(event: FocusEvent<HTMLDivElement>) {
    if (event.currentTarget.contains(event.relatedTarget)) return;
    if (title.trim() === '' && !create.isPending && !reading) onClose();
  }

  return (
    <div className="db-quick-add" onBlur={onBlur}>
      <input
        ref={input}
        value={title}
        autoComplete="off"
        placeholder="Title, Enter to add"
        aria-label={`New ticket in ${name}`}
        aria-invalid={message === undefined ? undefined : true}
        aria-describedby={message === undefined ? undefined : errorId}
        onChange={(event) => {
          setTitle(event.target.value);
          if (create.isError) create.reset();
          setUnreadable(false);
        }}
        onKeyDown={onKeyDown}
      />
      <FieldError id={errorId} message={message} />
      <button
        type="button"
        className="db-quick-more"
        onClick={() => {
          onMore(title.trim());
        }}
      >
        More...
      </button>
    </div>
  );
}
