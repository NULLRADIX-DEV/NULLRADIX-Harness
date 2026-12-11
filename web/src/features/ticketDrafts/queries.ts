import { queryOptions, useMutation, useQueryClient } from '@tanstack/react-query';
import { api, type components } from '../../shared/api/client';
import { unwrap, unwrapEmpty } from '../../shared/api/errors';
import type { ChangeRegistry } from '../../shared/live/registry';
import { boardKeys } from '../boards/queries';
import { runKeys } from '../runs/queries';
import { ticketKeys } from '../tickets/queries';
import { forgetDraft, keepDraft, type DraftDocument } from './draftStore';

export type TicketDraft = components['schemas']['TicketDraftDto'];
export type TicketDraftState = components['schemas']['TicketDraftStateDto'];
export type DraftItem = components['schemas']['TicketDraftItemDto'];
export type DraftInput = components['schemas']['TicketDraftInput'];
export type DraftSource = components['schemas']['DraftSourceDto'];
export type DraftDocumentRef = components['schemas']['DraftDocument'];
export type DroppedDraft = components['schemas']['DroppedDraftDto'];
export type CreatedTicket = components['schemas']['TicketDto'];

export const ticketDraftKeys = {
  all: ['ticket-drafts'] as const,
  one: (runId: string) => [...ticketDraftKeys.all, runId] as const,
};

// A draft is a plain run, so it follows the changes of runs.
export const ticketDraftsLive: ChangeRegistry = {
  run: [ticketDraftKeys.all],
};

export function ticketDraftQuery(runId: string) {
  return queryOptions({
    queryKey: ticketDraftKeys.one(runId),
    queryFn: async () =>
      unwrap(await api.GET('/api/v1/ticket-drafts/{runId}', { params: { path: { runId } } })),
  });
}

// A text, or a document of the board with its title for the toast; the daemon takes one of them.
export type StartDraftVars = { projectId: string; boardId: string } & (
  { text: string; document?: undefined } | { document: DraftDocument; text?: undefined }
);

export function useStartTicketDraft() {
  const client = useQueryClient();
  return useMutation({
    mutationFn: async ({ projectId, boardId, text, document }: StartDraftVars) =>
      unwrap(
        await api.POST('/api/v1/projects/{projectId}/boards/{boardId}/ticket-drafts', {
          params: { path: { projectId, boardId } },
          body: document === undefined ? { text } : { document: { path: document.path } },
        }),
      ),
    // kept here, not in the caller: the dialog may be gone when the answer comes
    onSuccess: (started, { boardId, document }) => {
      keepDraft(boardId, started.runId, document ?? null);
      client.setQueryData(ticketDraftKeys.one(started.runId), started);
    },
  });
}

export function useCancelTicketDraft() {
  const client = useQueryClient();
  return useMutation({
    mutationFn: async (runId: string) => {
      unwrapEmpty(
        await api.DELETE('/api/v1/ticket-drafts/{runId}', { params: { path: { runId } } }),
      );
    },
    // the run may have ended first: the draft is read again either way
    onSettled: async () => {
      await Promise.all([
        client.invalidateQueries({ queryKey: ticketDraftKeys.all }),
        client.invalidateQueries({ queryKey: runKeys.all }),
      ]);
    },
  });
}

export interface AcceptDraftVars {
  projectId: string;
  boardId: string;
  runId: string;
  drafts: DraftInput[];
  // the document the drafts came from; the tickets get its path as their spec
  document?: DraftDocumentRef;
}

export function useAcceptTicketDrafts() {
  const client = useQueryClient();
  return useMutation({
    mutationFn: async ({ projectId, boardId, runId, drafts, document }: AcceptDraftVars) =>
      unwrap(
        await api.POST(
          '/api/v1/projects/{projectId}/boards/{boardId}/ticket-drafts/{runId}/accept',
          {
            params: { path: { projectId, boardId, runId } },
            body: document === undefined ? { drafts } : { drafts, document },
          },
        ),
      ).items,
    onSuccess: (_created, { boardId, runId }) => {
      forgetDraft(boardId, runId);
    },
    onSettled: async () => {
      await Promise.all([
        client.invalidateQueries({ queryKey: ticketKeys.all }),
        client.invalidateQueries({ queryKey: boardKeys.all }),
      ]);
    },
  });
}
