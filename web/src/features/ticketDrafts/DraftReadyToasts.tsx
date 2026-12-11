import { useQuery } from '@tanstack/react-query';
import { useEffect, useRef } from 'react';
import { useNavigate } from 'react-router';
import { useToast } from '../../shared/ui/Toast';
import { isShown, useDocumentBoards, useStoredRun } from './draftStore';
import { ticketDraftQuery } from './queries';

// Where the drafts of a document open: the docs page asks for them once.
function draftsPath(boardId: string, path: string): string {
  const query = new URLSearchParams({ board: boardId, path, drafts: '1' });
  return `/docs?${query.toString()}`;
}

export function readyMessage(title: string): string {
  return `Ticket drafts for ${title} are ready`;
}

// Follows the kept draft of one board; a run seen running that turns ready is announced once.
function WatchBoard({ boardId }: { boardId: string }) {
  const toast = useToast();
  const navigate = useNavigate();
  const stored = useStoredRun(boardId);
  const watched = stored?.document == null ? null : stored;
  const run = useQuery({ ...ticketDraftQuery(watched?.runId ?? ''), enabled: watched !== null });
  const state = run.data?.state;
  const seenRunning = useRef<string | null>(null);

  useEffect(() => {
    if (watched?.document == null) return;
    const { runId, document } = watched;
    if (state === 'running') {
      seenRunning.current = runId;
      return;
    }
    if (state !== 'ready' || seenRunning.current !== runId) return;
    seenRunning.current = null;
    // a dialog that shows the run already tells the person
    if (isShown(runId)) return;
    toast({
      message: readyMessage(document.title),
      tone: 'success',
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
