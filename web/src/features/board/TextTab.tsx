import { useQuery } from '@tanstack/react-query';
import { useEffect, useRef, useState, type KeyboardEvent } from 'react';
import { cardsQuery, type Ticket } from '../tickets/queries';
import type { TicketActions } from './useTicketActions';
import { MarkdownEditor, MarkdownView, MermaidBlock } from '../markdown/lazy';
import { Button } from '../../shared/ui/Button';
import { IconButton } from '../../shared/ui/IconButton';
import { useUnsavedChanges } from '../settings/unsaved';
import { useResolved } from './useDraft';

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
  const [uploads, setUploads] = useState(0);
  // set when a settled conflict ended the edit, so the focus can go back to the tab
  const [returnFocus, setReturnFocus] = useState(false);
  const bar = useRef<HTMLDivElement>(null);
  const text = ticket[field];
  useUnsavedChanges(edit !== null && edit.draft !== text);
  // Keep mine leaves the editor only if nothing more was typed while the choice was open
  useResolved(actions.resolved, [field], (outcome, kept) => {
    const saved = kept[field];
    if (outcome === 'kept' && edit !== null && typeof saved === 'string' && edit.draft !== saved) {
      setEdit({ draft: edit.draft, from: saved });
    } else {
      setEdit(null);
      setReturnFocus(edit !== null);
    }
  });
  // the focus went with the editor: it goes to the Edit button unless it found its place already
  useEffect(() => {
    if (!returnFocus || edit !== null || document.activeElement !== document.body) return;
    bar.current?.querySelector('button')?.focus();
  }, [returnFocus, edit]);
  const diagram = field === 'diagram';
  const title = `${ticket.key} ${label}`;
  // the board already holds this list; it only feeds the suggestions after `#`
  const { data: tickets = [] } = useQuery({
    ...cardsQuery(ticket.boardId),
    enabled: edit !== null && !diagram,
  });

  async function save() {
    if (edit === null || actions.saving || uploads > 0) return;
    const change: Partial<Record<TextField, string>> = {};
    change[field] = edit.draft;
    if (edit.draft !== text && text !== edit.from) actions.conflict(change);
    else if (await actions.save(change)) setEdit(null);
  }

  function tick(next: string) {
    if (actions.busy) return;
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
          onUploadsChange={setUploads}
        />
        <div className="actions">
          <Button
            type="button"
            variant="primary"
            disabled={actions.busy || uploads > 0 || edit.draft === text}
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
      <div ref={bar} className="actions">
        <IconButton
          icon="edit"
          label="Edit"
          type="button"
          onClick={() => {
            setReturnFocus(false);
            setEdit({ draft: text, from: text });
          }}
        />
      </div>
      {text.trim() === '' ? (
        <p className="muted">{empty}</p>
      ) : diagram ? (
        <MermaidBlock source={text} title={title} />
      ) : (
        <MarkdownView source={text} diagramTitle={title} onChange={tick} />
      )}
    </>
  );
}
