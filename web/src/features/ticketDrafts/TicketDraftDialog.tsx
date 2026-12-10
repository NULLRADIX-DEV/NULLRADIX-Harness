import { useQuery } from '@tanstack/react-query';
import { useEffect, useId, useState, type SubmitEvent } from 'react';
import { ApiProblemError } from '../../shared/api/errors';
import { Dialog } from '../../shared/ui/Dialog';
import { useToast } from '../../shared/ui/Toast';
import type { Board } from '../boards/queries';
import { ReviewStep } from './DraftReview';
import {
  FailedStep,
  LoadFailedStep,
  LoadingStep,
  TextStep,
  WaitingStep,
  textLength,
} from './DraftSteps';
import { TEXT_MAX, inputOf, rowsOf, type DraftRow } from './draftModel';
import { forgetDraft, keepDraft, storedDraft } from './draftStore';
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
  const start = useStartTicketDraft();
  const cancel = useCancelTicketDraft();
  const accept = useAcceptTicketDrafts();
  const query = useQuery({ ...ticketDraftQuery(runId ?? ''), enabled: runId !== null });
  const draft = runId === null ? undefined : query.data;
  // a draft the daemon does not know or that was cancelled has nothing to resume
  const stale = runId !== null && (isGone(query.error) || draft?.state === 'cancelled');
  const active = stale ? null : runId;
  const shown = stale ? undefined : draft;

  useEffect(() => {
    if (stale) forgetDraft(board.id);
  }, [stale, board.id]);

  if (shown?.state === 'ready' && edit?.runId !== shown.runId) {
    setEdit({ runId: shown.runId, rows: rowsOf(shown.drafts) });
  }
  const rows = shown?.state === 'ready' && edit?.runId === shown.runId ? edit.rows : [];
  const removed = shown?.state === 'ready' && rows.length !== shown.drafts.length;
  const pending = start.isPending || cancel.isPending || accept.isPending;

  function toText() {
    forgetDraft(board.id);
    setRunId(null);
    start.reset();
    cancel.reset();
    accept.reset();
  }

  function leave(forget: boolean) {
    if (forget) forgetDraft(board.id);
    onClose();
  }

  // a run that ended first has its result shown instead, unless the person wants it gone
  function stop(done: () => void, whenEnded: boolean) {
    if (runId === null) return;
    cancel.mutate(runId, {
      onSuccess: done,
      onError: (error) => {
        if (whenEnded && error instanceof ApiProblemError && error.code === 'run-finished') done();
      },
    });
  }

  function generate() {
    start.mutate(
      { projectId: board.projectId, boardId: board.id, text },
      {
        onSuccess: (started) => {
          keepDraft(board.id, started.runId);
          setRunId(started.runId);
        },
      },
    );
  }

  function create() {
    if (shown?.state !== 'ready' || rows.length === 0) return;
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
          leave(true);
        },
      },
    );
  }

  function submit(event: SubmitEvent<HTMLFormElement>) {
    event.preventDefault();
    if (pending) return;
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
            rows={rows}
            onRows={(next) => {
              setEdit({ runId: shown.runId, rows: next });
            }}
            dropped={shown.dropped}
            problem={acceptProblem(accept.error)}
            rowProblems={rowProblems(accept.error)}
            pending={accept.isPending}
            onDiscard={() => {
              leave(true);
            }}
            onRetry={toText}
          />
        );
      case 'cancelled':
        return null;
    }
  }

  return (
    <Dialog
      labelledBy={titleId}
      className="panel db-modal draft-dialog"
      onSubmit={submit}
      onEscape={() => {
        if (!pending) leave(shown?.state === 'failed');
      }}
      backdropDirty={(runId === null && text.trim() !== '') || removed}
      backdropPending={pending}
    >
      <h2 id={titleId}>Tickets from text</h2>
      {body()}
    </Dialog>
  );
}
