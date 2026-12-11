import { useId, useState, type SubmitEvent } from 'react';
import { Button } from '../../shared/ui/Button';
import { Dialog } from '../../shared/ui/Dialog';
import { FormError } from '../../shared/ui/FormError';
import { ticketCount } from '../board/boardMessages';
import { forgetDraft } from '../ticketDrafts/draftStore';
import { cancelProblem, isOver } from '../ticketDrafts/messages';
import { useCancelTicketDraft } from '../ticketDrafts/queries';
import type { DocDraft } from './docDrafts';

export function manyTicketsMessage(count: number): string {
  return `${ticketCount(count)} already came from this document. Create more?`;
}

const STATUS: Readonly<Record<string, string>> = {
  running: 'Claude is writing tickets for this document.',
  ready: 'The drafts are ready to review.',
  failed: 'The last draft failed.',
};

function MoreTicketsDialog({
  count,
  onConfirm,
  onClose,
}: {
  count: number;
  onConfirm: () => void;
  onClose: () => void;
}) {
  const titleId = useId();
  const bodyId = useId();
  function submit(event: SubmitEvent<HTMLFormElement>) {
    event.preventDefault();
    onConfirm();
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
      <h2 id={titleId}>Create more tickets?</h2>
      <p id={bodyId}>{manyTicketsMessage(count)}</p>
      <div className="actions">
        <Button type="submit" variant="primary">
          Create more
        </Button>
        <Button type="button" autoFocus onClick={onClose}>
          Cancel
        </Button>
      </div>
    </Dialog>
  );
}

// What Claude can do with the open document; the drafts are kept in this browser.
export function DocTools({
  boardId,
  ticketTotal,
  tooLarge,
  draft,
  onCreate,
  onOpen,
}: {
  boardId: string;
  // the tickets that came from the document; undefined while they are read
  ticketTotal: number | undefined;
  tooLarge: boolean;
  // the stored draft of this document, if there is one
  draft: DocDraft | null;
  onCreate: () => void;
  onOpen: () => void;
}) {
  const [asking, setAsking] = useState(false);
  const cancel = useCancelTicketDraft();
  const known = ticketTotal !== undefined;
  const status = draft?.state == null ? undefined : STATUS[draft.state];

  function create() {
    if (ticketTotal !== undefined && ticketTotal > 0) setAsking(true);
    else onCreate();
  }

  function discard() {
    if (draft === null) return;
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
    <section className="docs-actions" aria-label="Create tickets">
      <h2 className="docs-tools-title">Claude</h2>
      <div className="docs-actions-buttons">
        <Button className="small" disabled={!known || tooLarge} onClick={create}>
          Create tickets
        </Button>
        {draft !== null && (
          <>
            <Button className="small" onClick={onOpen}>
              Open drafts
            </Button>
            <Button className="small" variant="ghost" disabled={cancel.isPending} onClick={discard}>
              Discard drafts
            </Button>
          </>
        )}
      </div>
      {tooLarge && <p className="muted docs-tools-note">This document is too large to read.</p>}
      {status !== undefined && <p className="muted docs-tools-note">{status}</p>}
      <FormError message={cancelProblem(cancel.error)} />
      {asking && ticketTotal !== undefined && (
        <MoreTicketsDialog
          count={ticketTotal}
          onConfirm={() => {
            setAsking(false);
            onCreate();
          }}
          onClose={() => {
            setAsking(false);
          }}
        />
      )}
    </section>
  );
}
