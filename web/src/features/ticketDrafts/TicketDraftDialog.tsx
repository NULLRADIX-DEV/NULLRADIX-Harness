import { useQuery, useQueryClient } from '@tanstack/react-query';
import { useEffect, useEffectEvent, useId, useState, type SubmitEvent } from 'react';
import { ApiProblemError } from '../../shared/api/errors';
import { Dialog } from '../../shared/ui/Dialog';
import { useToast } from '../../shared/ui/Toast';
import type { Board } from '../boards/queries';
import { ReviewStep, type Leaving } from './DraftReview';
import {
  BusyStep,
  FailedStep,
  LoadFailedStep,
  LoadingStep,
  StartingStep,
  TextStep,
  WaitingStep,
  textLength,
} from './DraftSteps';
import { TEXT_MAX, canCreate, inputOf, isEdited, rowsOf, type DraftRow } from './draftModel';
import { forgetDraft, showRun, storedRun, type DraftDocument, type StoredRun } from './draftStore';
import {
  GONE_MESSAGE,
  acceptProblem,
  cancelProblem,
  createdMessage,
  isBusy,
  isOver,
  rowProblems,
  startProblem,
  textProblem,
  type RowProblems,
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

const NO_REFUSAL: RowProblems = new Map();

interface Edit {
  runId: string;
  rows: DraftRow[];
}

// A text or a document becomes drafts in a daemon run; nothing is written before Create.
export function TicketDraftDialog({
  board,
  document,
  resume = false,
  onClose,
}: {
  board: Board;
  document?: DraftDocument;
  // show the draft this browser kept for the board instead of starting one
  resume?: boolean;
  onClose: () => void;
}) {
  const titleId = useId();
  const toast = useToast();
  const client = useQueryClient();
  const starting = document !== undefined && !resume;
  // the last draft of this board resumes where it was
  const [runId, setRunId] = useState<string | null>(() =>
    starting ? null : (storedRun(board.id)?.runId ?? null),
  );
  // the document of the run on show; the tickets are created for it
  const [from, setFrom] = useState<DraftDocument | null>(() =>
    starting ? document : (storedRun(board.id)?.document ?? document ?? null),
  );
  const [text, setText] = useState('');
  const [edit, setEdit] = useState<Edit | null>(null);
  const [leaving, setLeaving] = useState<Leaving | null>(null);
  // what the last Create was refused for, by the id of the draft
  const [refused, setRefused] = useState<RowProblems>(NO_REFUSAL);
  const start = useStartTicketDraft();
  const cancel = useCancelTicketDraft();
  const accept = useAcceptTicketDrafts();
  const query = useQuery({ ...ticketDraftQuery(runId ?? ''), enabled: runId !== null });
  const draft = runId === null ? undefined : query.data;
  // the kept run that made a start refuse, to see whether it still writes
  const other = isBusy(start.error) ? storedRun(board.id) : null;
  const otherRun = useQuery({
    ...ticketDraftQuery(other?.runId ?? ''),
    enabled: other !== null,
    refetchOnMount: 'always',
  });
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

  // the ready toast stays away from a run this dialog shows
  useEffect(() => (active === null ? undefined : showRun(active)), [active]);

  const begin = useEffectEvent(() => {
    generate();
  });
  // only the first start is automatic; Try again starts the next
  useEffect(() => {
    if (starting) begin();
  }, [starting]);

  if (shown?.state === 'ready' && edit?.runId !== shown.runId) {
    setEdit({ runId: shown.runId, rows: rowsOf(shown.drafts) });
  }
  const rows = shown?.state === 'ready' && edit?.runId === shown.runId ? edit.rows : [];
  const edited = shown?.state === 'ready' && isEdited(rows, shown.drafts);
  const pending = start.isPending || cancel.isPending || accept.isPending;
  // the question belongs to the review: a run that went away takes it along
  if (leaving !== null && shown?.state !== 'ready') setLeaving(null);
  // the first refused draft that is still there
  const refusedAt = rows.findIndex((row) => refused.has(row.id));

  function toText() {
    if (runId !== null) forgetDraft(board.id, runId);
    setRunId(null);
    start.reset();
    cancel.reset();
    accept.reset();
    setRefused(NO_REFUSAL);
    setLeaving(null);
    setFrom(document ?? null);
    // a document has no text to go back to: the next run starts at once
    if (document !== undefined) generate();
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

  function follow(other: StoredRun) {
    setRunId(other.runId);
    setFrom(other.document);
    // the refusal is answered: it must not show again when the text comes back
    start.reset();
  }

  function generate() {
    const where = { projectId: board.projectId, boardId: board.id };
    start.mutate(document === undefined ? { ...where, text } : { ...where, document }, {
      onSuccess: (started) => {
        setRunId(started.runId);
        setFrom(document ?? null);
      },
      // another tab or visit already writes a draft for this board: follow it
      onError: (error) => {
        if (!isBusy(error)) return;
        const kept = storedRun(board.id);
        if (kept === null) return;
        // only a run that still writes is followed; a ready one keeps waiting for its review
        void client.query({ ...ticketDraftQuery(kept.runId), staleTime: 0 }).then(
          (run) => {
            if (run.state !== 'running') return;
            // a draft of another document is offered, not opened over this one
            if (document === undefined || kept.document?.path === document.path) follow(kept);
          },
          () => undefined,
        );
      },
    });
  }

  function create() {
    if (shown?.state !== 'ready' || !canCreate(rows)) return;
    // the refusal names drafts by their place in this request
    const sent = rows.map((row) => row.id);
    setRefused(NO_REFUSAL);
    accept.mutate(
      {
        projectId: board.projectId,
        boardId: board.id,
        runId: shown.runId,
        drafts: rows.map(inputOf),
        ...(from === null ? {} : { document: { path: from.path } }),
      },
      {
        onSuccess: (created) => {
          toast({ message: createdMessage(created.map((ticket) => ticket.key)), tone: 'success' });
          onClose();
        },
        onError: (error) => {
          setRefused(rowProblems(error, sent));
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
    if (active === null && document !== undefined) {
      if (isBusy(start.error) && other !== null) {
        if (otherRun.data === undefined || otherRun.isFetching) {
          return <StartingStep title={document.title} onClose={onClose} />;
        }
        if (otherRun.data.state === 'running') {
          return (
            <BusyStep
              other={other.document}
              onOpen={() => {
                follow(other);
              }}
              onClose={onClose}
            />
          );
        }
      }
      if (start.isError) {
        return (
          <FailedStep
            message={startProblem(start.error) ?? GONE_MESSAGE}
            onRetry={generate}
            onClose={onClose}
          />
        );
      }
      // a resumed run that is gone has nothing to show; a new start is not made unasked
      if (resume && start.isIdle) {
        return <FailedStep message={GONE_MESSAGE} onRetry={generate} onClose={onClose} />;
      }
      return <StartingStep title={document.title} onClose={onClose} />;
    }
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
            fromDocument={from !== null}
            pending={cancel.isPending}
            problem={cancelProblem(cancel.error)}
            onCancel={() => {
              // a document has no text to go back to; a run that ended meanwhile shows its result
              if (from !== null) {
                stop(() => {
                  leave(true);
                }, false);
              } else {
                stop(toText, false);
              }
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
            dropped={shown.dropped}
            problem={acceptProblem(accept.error, refused, refusedAt < 0 ? null : refusedAt)}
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
      <h2 id={titleId}>{from === null ? 'Tickets from text' : `Tickets from ${from.title}`}</h2>
      {body()}
    </Dialog>
  );
}
