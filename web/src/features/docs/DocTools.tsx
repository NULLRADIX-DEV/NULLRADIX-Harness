import { useId, useState, type ReactNode, type SubmitEvent } from 'react';
import { Button } from '../../shared/ui/Button';
import { Dialog } from '../../shared/ui/Dialog';
import { FormError } from '../../shared/ui/FormError';
import { ticketCount } from '../board/boardMessages';
import { forgetDraft } from '../ticketDrafts/draftStore';
import { cancelProblem, isOver } from '../ticketDrafts/messages';
import { useCancelTicketDraft } from '../ticketDrafts/queries';
import type { DocDraft } from './docDrafts';

export function manyTicketsMessage(count: number | null): string {
  return count === null
    ? 'Tickets may already have come from this document. Create more?'
    : `${ticketCount(count)} already came from this document. Create more?`;
}

export function waitingMessage(title: string): string {
  return `Drafts for ${title} are waiting for review. Starting a new draft drops them.`;
}

const STATUS: Readonly<Record<string, string>> = {
  running: 'Claude is writing tickets for this document.',
  ready: 'The drafts are ready to review.',
  failed: 'The last draft failed.',
};

type Question = 'waiting' | 'more' | 'discard';

// A question before something is lost or repeated; the first button is the focused one.
function Ask({
  title,
  message,
  onClose,
  children,
}: {
  title: string;
  message: string;
  onClose: () => void;
  children: ReactNode;
}) {
  const titleId = useId();
  const bodyId = useId();
  function submit(event: SubmitEvent<HTMLFormElement>) {
    event.preventDefault();
  }
  return (
    <Dialog
      labelledBy={titleId}
      describedBy={bodyId}
      role="alertdialog"
      className="panel db-dialog"
      onSubmit={submit}
      onEscape={onClose}
    >
      <h2 id={titleId}>{title}</h2>
      <p id={bodyId}>{message}</p>
      <div className="actions">{children}</div>
    </Dialog>
  );
}

// What Claude can do with the open document; the drafts are kept in this browser.
export function DocTools({
  boardId,
  ticketTotal,
  tooLarge,
  draft,
  waiting,
  onCreate,
  onOpen,
}: {
  boardId: string;
  // the tickets that came from the document; undefined while they are read, null if unreadable
  ticketTotal: number | null | undefined;
  tooLarge: boolean;
  // the stored draft of this document, if there is one
  draft: DocDraft | null;
  // the draft of any document of the board that is ready and not reviewed; a new run drops it
  waiting: DocDraft | null;
  onCreate: () => void;
  onOpen: (draft: DocDraft) => void;
}) {
  const headingId = useId();
  const [asking, setAsking] = useState<Question | null>(null);
  const cancel = useCancelTicketDraft();
  const known = ticketTotal !== undefined;
  const status = draft?.state == null ? undefined : STATUS[draft.state];
  const close = () => {
    setAsking(null);
  };

  function proceed() {
    if (ticketTotal === null || (ticketTotal !== undefined && ticketTotal > 0)) {
      setAsking('more');
    } else {
      setAsking(null);
      onCreate();
    }
  }

  function create() {
    if (waiting === null) proceed();
    else setAsking('waiting');
  }

  function discard() {
    if (draft === null) return;
    setAsking(null);
    const forget = () => {
      forgetDraft(boardId, draft.runId);
    };
    // a running draft is stopped first; one that ended meanwhile is simply forgotten
    if (draft.state !== 'running') {
      forget();
      return;
    }
    cancel.mutate(draft.runId, {
      onSuccess: forget,
      onError: (error) => {
        if (isOver(error)) forget();
      },
    });
  }

  return (
    <section className="docs-actions" aria-labelledby={headingId}>
      <h2 id={headingId} className="docs-tools-title">
        Claude
      </h2>
      <div className="docs-actions-buttons">
        <Button className="small" disabled={!known || tooLarge} onClick={create}>
          Create tickets
        </Button>
        {draft !== null && (
          <>
            <Button
              className="small"
              onClick={() => {
                onOpen(draft);
              }}
            >
              Open drafts
            </Button>
            <Button
              className="small"
              variant="ghost"
              disabled={cancel.isPending}
              onClick={() => {
                setAsking('discard');
              }}
            >
              Discard drafts
            </Button>
          </>
        )}
      </div>
      {tooLarge && <p className="muted docs-tools-note">This document is too large to read.</p>}
      {status !== undefined && <p className="muted docs-tools-note">{status}</p>}
      <FormError message={cancelProblem(cancel.error)} />
      {asking === 'waiting' && waiting !== null && (
        <Ask
          title="Drop the waiting drafts?"
          message={waitingMessage(waiting.title)}
          onClose={close}
        >
          <Button
            type="button"
            variant="primary"
            autoFocus
            onClick={() => {
              setAsking(null);
              onOpen(waiting);
            }}
          >
            Open drafts
          </Button>
          <Button type="button" variant="danger" onClick={proceed}>
            Start a new draft
          </Button>
          <Button type="button" onClick={close}>
            Cancel
          </Button>
        </Ask>
      )}
      {asking === 'more' && ticketTotal !== undefined && (
        <Ask title="Create more tickets?" message={manyTicketsMessage(ticketTotal)} onClose={close}>
          <Button
            type="button"
            variant="primary"
            onClick={() => {
              setAsking(null);
              onCreate();
            }}
          >
            Create more
          </Button>
          <Button type="button" autoFocus onClick={close}>
            Cancel
          </Button>
        </Ask>
      )}
      {asking === 'discard' && draft !== null && (
        <Ask
          title="Discard the drafts?"
          message={
            draft.state === 'running'
              ? `Claude is still writing the tickets for ${draft.title}. Discarding stops it.`
              : `The drafts for ${draft.title} are dropped. Nothing else keeps them.`
          }
          onClose={close}
        >
          <Button type="button" variant="danger" onClick={discard}>
            Discard drafts
          </Button>
          <Button type="button" autoFocus onClick={close}>
            Cancel
          </Button>
        </Ask>
      )}
    </section>
  );
}
