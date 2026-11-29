import { useQuery } from '@tanstack/react-query';
import { useState, type KeyboardEvent } from 'react';
import { ticketsQuery, type Ticket } from '../tickets/queries';
import type { TicketActions } from './useTicketActions';
import { Button } from '../../shared/ui/Button';
import { MarkdownEditor } from '../markdown/MarkdownEditor';
import { MarkdownView } from '../markdown/MarkdownView';
import { MermaidBlock } from '../markdown/MermaidBlock';
import { toggleTask } from '../markdown/tasks';

export type TextField = 'description' | 'acceptance' | 'plan' | 'handbook' | 'diagram';

// `from` is the saved text the draft started from.
interface Edit {
  draft: string;
  from: string;
}

// A long text of a ticket: rendered as Markdown, or as Mermaid for the diagram, edited in place.
export function TextTab({
  ticket,
  field,
  label,
  empty,
  actions,
}: {
  ticket: Ticket;
  field: TextField;
  label: string;
  empty: string;
  actions: TicketActions;
}) {
  const [edit, setEdit] = useState<Edit | null>(null);
  const text = ticket[field];
  const diagram = field === 'diagram';
  const title = `${ticket.key} ${label}`;
  // the board already holds this list; it only feeds the suggestions after `#`
  const { data: tickets = [] } = useQuery({
    ...ticketsQuery(ticket.boardId),
    enabled: edit !== null && !diagram,
  });

  async function save() {
    if (edit === null || actions.busy) return;
    if (edit.draft !== text && text !== edit.from) {
      setEdit({ ...edit, from: text });
      actions.conflict(label);
      return;
    }
    const change: Partial<Record<TextField, string>> = {};
    change[field] = edit.draft;
    if (await actions.save(change)) setEdit(null);
  }

  function tick(index: number) {
    if (actions.busy) return;
    const next = toggleTask(text, index);
    if (next === null) return;
    const change: Partial<Record<TextField, string>> = {};
    change[field] = next;
    void actions.save(change);
  }

  function onKeyDown(event: KeyboardEvent<HTMLTextAreaElement>) {
    if (event.key === 'Escape') {
      // keep the panel open; only an unchanged draft leaves edit mode
      event.stopPropagation();
      if (edit?.draft === text) setEdit(null);
    } else if (event.key === 'Enter' && (event.ctrlKey || event.metaKey)) {
      event.preventDefault();
      void save();
    }
  }

  if (edit !== null) {
    return (
      <>
        <MarkdownEditor
          label={label}
          rows={14}
          value={edit.draft}
          autoFocus
          kind={diagram ? 'diagram' : 'markdown'}
          diagramTitle={title}
          tickets={tickets.filter((other) => other.key !== ticket.key)}
          onChange={(draft) => {
            setEdit((before) => (before === null ? null : { ...before, draft }));
          }}
          onKeyDown={onKeyDown}
        />
        <div className="actions">
          <Button
            type="button"
            variant="primary"
            disabled={actions.busy || edit.draft === text}
            onClick={() => void save()}
          >
            Save (Ctrl+Enter)
          </Button>
          <Button
            type="button"
            onClick={() => {
              setEdit(null);
            }}
          >
            Cancel
          </Button>
        </div>
      </>
    );
  }
  return (
    <>
      <div className="actions">
        <Button
          type="button"
          onClick={() => {
            setEdit({ draft: text, from: text });
          }}
        >
          Edit
        </Button>
      </div>
      {text.trim() === '' ? (
        <p className="muted">{empty}</p>
      ) : diagram ? (
        <MermaidBlock source={text} title={title} />
      ) : (
        <MarkdownView source={text} diagramTitle={title} onToggleTask={tick} />
      )}
    </>
  );
}
