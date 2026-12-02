import { useEffect, useId, useRef, useState, type FocusEvent, type KeyboardEvent } from 'react';
import { fieldErrors } from '../../shared/api/fieldErrors';
import { FieldError } from '../../shared/ui/FormError';
import { COLUMN_LABELS } from '../tickets/labels';
import { useCreateTicket, type Column, type Ticket, type TicketStatus } from '../tickets/queries';
import type { Board } from '../boards/queries';
import { createProblem } from './messages';

// Done and not-needed need acceptance or a person; waiting and in-progress follow from work.
const CREATABLE: ReadonlySet<Column> = new Set(['backlog', 'in-planning', 'planned']);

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
  const errorId = useId();
  const name = COLUMN_LABELS[column];
  const message =
    create.error === null
      ? undefined
      : (fieldErrors(create.error)['title'] ?? createProblem(create.error) ?? undefined);

  useEffect(() => {
    input.current?.focus();
  }, []);

  function submit() {
    const text = title.trim();
    if (text === '' || create.isPending) return;
    create.mutate(
      { projectId: board.projectId, boardId: board.id, input: { title: text, status: column } },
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
      else submit();
    }
  }

  function onBlur(event: FocusEvent<HTMLDivElement>) {
    if (event.currentTarget.contains(event.relatedTarget)) return;
    if (title.trim() === '' && !create.isPending) onClose();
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
