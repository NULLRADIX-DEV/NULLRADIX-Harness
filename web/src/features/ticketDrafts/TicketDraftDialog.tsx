import { useQuery } from '@tanstack/react-query';
import { useEffect, useId, useMemo, useState, type SubmitEvent } from 'react';
import { ApiProblemError } from '../../shared/api/errors';
import { Dialog } from '../../shared/ui/Dialog';
import { useToast } from '../../shared/ui/Toast';
import type { Board } from '../boards/queries';
import { ReviewStep, type Leaving } from './DraftReview';
import {
  FailedStep,
  LoadFailedStep,
  LoadingStep,
  TextStep,
  WaitingStep,
  textLength,
} from './DraftSteps';
import { TEXT_MAX, canCreate, inputOf, isEdited, rowsOf, type DraftRow } from './draftModel';
import { forgetDraft, storedDraft } from './draftStore';
import {
  acceptProblem,
  cancelProblem,
  createdMessage,
  rowProblems,
  startProblem,
  textProblem,
} from './messages';
import {
  ticketDraftQuery,
  useAcceptTicketDrafts,
  useCancelTicketDraft,
  useStartTicketDraft,
} from './queries';
import './ticketDrafts.css';

function isGone(error: unknown): boolean {
  return error instanceof ApiProblemError && error.status === 404;
}

// A cancel that came too late: the run ended or was never there.
function isOver(error: unknown): boolean {
  return (
    error instanceof ApiProblemError && (error.code === 'run-finished' || error.status === 404)
  );
}

interface Edit {
  runId: string;
  rows: DraftRow[];
}

// A rough text becomes drafts in a daemon run; nothing is written to the board before Create.
export function TicketDraftDialog({ board, onClose }: { board: Board; onClose: () => void }) {
  const titleId = useId();
  const toast = useToast();
  // the last draft of this board resumes where it was
  const [runId, setRunId] = useState<string | null>(() => storedDraft(board.id));
  const [text, setText] = useState('');
  const [edit, setEdit] = useState<Edit | null>(null);
  const [leaving, setLeaving] = useState<Leaving | null>(null);
  const start = useStartTicketDraft();
  const cancel = useCancelTicketDraft();
  const accept = useAcceptTicketDrafts();
  const query = useQuery({ ...ticketDraftQuery(runId ?? ''), enabled: runId !== null });
  const draft = runId === null ? undefined : query.data;
  // a draft the daemon does not know, of another board, or cancelled has nothing to resume
  const stale =
    runId !== null &&
    (isGone(query.error) ||
      draft?.state === 'cancelled' ||
      (draft !== undefined && draft.boardId !== board.id));
  const active = stale ? null : runId;
  const shown = stale ? undefined : draft;

  useEffect(() => {
    if (stale) forgetDraft(board.id, runId);
  }, [stale, runId, board.id]);

  if (shown?.state === 'ready' && edit?.runId !== shown.runId) {
    setEdit({ runId: shown.runId, rows: rowsOf(shown.drafts) });
  }
  const rows = shown?.state === 'ready' && edit?.runId === shown.runId ? edit.rows : [];
  const edited = shown?.state === 'ready' && isEdited(rows, shown.drafts);
  const pending = start.isPending || cancel.isPending || accept.isPending;
  const refused = useMemo(() => rowProblems(accept.error), [accept.error]);

  function toText() {
    if (runId !== null) forgetDraft(board.id, runId);
    setRunId(null);
    start.reset();
    cancel.reset();
    accept.reset();
    setLeaving(null);
  }

  function close() {
    if (!pending) leave(shown?.state === 'failed');
  }

  // edited drafts are not thrown away without asking
  function ask(kind: Leaving, go: () => void) {
    if (edited) setLeaving(kind);
    else go();
  }

  function leave(forget: boolean) {
    if (forget && runId !== null) forgetDraft(board.id, runId);
    onClose();
  }

  // a run that ended first has its result shown instead, unless the person wants it gone
  function stop(done: () => void, whenEnded: boolean) {
    if (runId === null) return;
    cancel.mutate(runId, {
      onSuccess: done,
      onError: (error) => {
        if (whenEnded && isOver(error)) done();
      },
    });
  }

  function generate() {
    start.mutate(
      { projectId: board.projectId, boardId: board.id, text },
      {
        onSuccess: (started) => {
          setRunId(started.runId);
        },
        // another tab or visit already writes a draft for this board: follow it
        onError: (error) => {
          if (!(error instanceof ApiProblemError) || error.code !== 'ticket-draft-running') return;
          const other = storedDraft(board.id);
          if (other === null) return;
          setRunId(other);
          // the refusal is answered: it must not show again when the text comes back
          start.reset();
        },
      },
    );
  }

  function create() {
    if (shown?.state !== 'ready' || !canCreate(rows)) return;
    accept.mutate(
      {
        projectId: board.projectId,
        boardId: board.id,
        runId: shown.runId,
        drafts: rows.map(inputOf),
      },
      {
        onSuccess: (created) => {
          toast({ message: createdMessage(created.map((ticket) => ticket.key)), tone: 'success' });
          onClose();
        },
      },
    );
  }

  function submit(event: SubmitEvent<HTMLFormElement>) {
    event.preventDefault();
    if (pending || leaving !== null) return;
    if (active === null) {
      const length = textLength(text);
      if (length > 0 && length <= TEXT_MAX) generate();
    } else if (shown?.state === 'ready') {
      create();
    }
  }

  function body() {
    if (active === null) {
      return (
        <TextStep
          text={text}
          onText={setText}
          pending={start.isPending}
          problem={startProblem(start.error)}
          fieldProblem={textProblem(start.error)}
          onCancel={onClose}
        />
      );
    }
    if (shown === undefined) {
      if (query.isError) {
        return (
          <LoadFailedStep
            onRetry={() => {
              void query.refetch();
            }}
            onClose={onClose}
          />
        );
      }
      return <LoadingStep onClose={onClose} />;
    }
    switch (shown.state) {
      case 'running':
        return (
          <WaitingStep
            since={shown.createdAt}
            pending={cancel.isPending}
            problem={cancelProblem(cancel.error)}
            onCancel={() => {
              stop(toText, false);
            }}
            onDiscard={() => {
              stop(() => {
                leave(true);
              }, true);
            }}
          />
        );
      case 'failed':
        return (
          <FailedStep
            message={shown.failure?.message ?? 'The run failed.'}
            onRetry={toText}
            onClose={() => {
              leave(true);
            }}
          />
        );
      case 'ready':
        return (
          <ReviewStep
            board={board}
            rows={rows}
            onRows={(next) => {
              setEdit({ runId: shown.runId, rows: next });
            }}
            onReshape={(next) => {
              // the refused rows were named by their old positions
              accept.reset();
              setEdit({ runId: shown.runId, rows: next });
            }}
            dropped={shown.dropped}
            problem={acceptProblem(accept.error)}
            refused={refused}
            pending={accept.isPending}
            leaving={leaving}
            onDiscard={() => {
              ask('discard', () => {
                leave(true);
              });
            }}
            onRetry={() => {
              ask('retry', toText);
            }}
            onLeave={() => {
              if (leaving === 'retry') toText();
              else leave(leaving === 'discard');
            }}
            onKeep={() => {
              setLeaving(null);
            }}
          />
        );
      case 'cancelled':
        return null;
    }
  }

  return (
    <Dialog
      labelledBy={titleId}
      className={
        shown?.state === 'ready'
          ? 'panel db-modal draft-dialog is-review'
          : 'panel db-modal draft-dialog'
      }
      onSubmit={submit}
      onEscape={() => {
        if (pending) return;
        if (leaving !== null) setLeaving(null);
        else ask('close', close);
      }}
      onBackdrop={close}
      backdropDirty={(active === null && text.trim() !== '') || edited}
      backdropPending={pending}
    >
      <h2 id={titleId}>Tickets from text</h2>
      {body()}
    </Dialog>
  );
}
