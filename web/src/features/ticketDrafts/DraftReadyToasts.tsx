import { useQuery } from '@tanstack/react-query';
import { useEffect, useRef } from 'react';
import { useNavigate } from 'react-router';
import { useToast } from '../../shared/ui/Toast';
import { ApiProblemError } from '../../shared/api/errors';
import { forgetDraft, isShown, useDocumentBoards, useStoredRun } from './draftStore';
import { ticketDraftQuery } from './queries';

// Where the drafts of a document open: the docs page asks for them once.
function draftsPath(boardId: string, path: string): string {
  const query = new URLSearchParams({ board: boardId, path, drafts: '1' });
  return `/docs?${query.toString()}`;
}

export function failedMessage(title: string): string {
  return `Ticket drafts for ${title} failed`;
}

export function readyMessage(title: string): string {
  return `Ticket drafts for ${title} are ready`;
}

// Follows the kept draft of one board; a run seen running that ends is announced once.
function WatchBoard({ boardId }: { boardId: string }) {
  const toast = useToast();
  const navigate = useNavigate();
  const stored = useStoredRun(boardId);
  const watched = stored?.document == null ? null : stored;
  const run = useQuery({ ...ticketDraftQuery(watched?.runId ?? ''), enabled: watched !== null });
  const state = run.data?.state;
  const seenRunning = useRef<string | null>(null);
  const gone =
    (run.error instanceof ApiProblemError && run.error.status === 404) || state === 'cancelled';
  const watchedRun = watched?.runId;

  // a run the daemon does not know or that was cancelled has nothing to watch
  useEffect(() => {
    if (gone && watchedRun !== undefined) forgetDraft(boardId, watchedRun);
  }, [gone, boardId, watchedRun]);

  useEffect(() => {
    if (watched?.document == null) return;
    const { runId, document } = watched;
    if (state === 'running') {
      seenRunning.current = runId;
      return;
    }
    if ((state !== 'ready' && state !== 'failed') || seenRunning.current !== runId) return;
    seenRunning.current = null;
    // a dialog that shows the run already tells the person
    if (isShown(runId)) return;
    toast({
      message: state === 'ready' ? readyMessage(document.title) : failedMessage(document.title),
      tone: state === 'ready' ? 'success' : 'danger',
      action: {
        label: 'Open',
        onAction: () => {
          void navigate(draftsPath(boardId, document.path));
        },
      },
    });
  }, [watched, state, boardId, toast, navigate]);

  return null;
}

// Tells the person on any page when a draft of a document they left running is ready.
export function DraftReadyToasts() {
  const boards = useDocumentBoards();
  return (
    <>
      {boards.map((boardId) => (
        <WatchBoard key={boardId} boardId={boardId} />
      ))}
    </>
  );
}
