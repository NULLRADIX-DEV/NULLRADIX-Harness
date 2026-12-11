import { useQuery } from '@tanstack/react-query';
import { useEffect } from 'react';
import { ApiProblemError } from '../../shared/api/errors';
import { forgetDraft, useStoredRun } from '../ticketDrafts/draftStore';
import { ticketDraftQuery, type TicketDraftState } from '../ticketDrafts/queries';

// Where the drafts of a document come from on the address: read once, then dropped.
export const DRAFTS_PARAM = 'drafts';

// The draft of a document this browser keeps for the board, and how far its run has come.
export interface DocDraft {
  runId: string;
  path: string;
  title: string;
  // null while the run is read
  state: TicketDraftState | null;
}

// A run that is gone, cancelled or has no document in `paths` (null: not known) has no draft.
export function useDocDraft(boardId: string, paths: ReadonlySet<string> | null): DocDraft | null {
  const stored = useStoredRun(boardId);
  const document = stored?.document ?? null;
  const run = useQuery({
    ...ticketDraftQuery(stored?.runId ?? ''),
    enabled: document !== null,
  });
  const gone =
    (run.error instanceof ApiProblemError && run.error.status === 404) ||
    run.data?.state === 'cancelled' ||
    (document !== null && paths !== null && !paths.has(document.path));
  const runId = stored?.runId;
  useEffect(() => {
    if (gone && runId !== undefined) forgetDraft(boardId, runId);
  }, [gone, boardId, runId]);
  if (stored === null || document === null || gone) return null;
  return {
    runId: stored.runId,
    path: document.path,
    title: document.title,
    state: run.data?.state ?? null,
  };
}
