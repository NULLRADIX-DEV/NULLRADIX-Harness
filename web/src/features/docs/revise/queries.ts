import { queryOptions, useMutation, useQueryClient } from '@tanstack/react-query';
import { api, type components } from '../../../shared/api/client';
import { unwrap, unwrapEmpty } from '../../../shared/api/errors';
import { REVISE_POLL_MS } from './poll';
import { keepRevision, type StoredRevision } from './reviseStore';

export type DocRevision = components['schemas']['DocRevisionDto'];

export const revisionKeys = {
  all: ['doc-revisions'] as const,
  one: (runId: string) => [...revisionKeys.all, runId] as const,
};

// The state of one run; while it runs the page asks again every few seconds.
export function docRevisionQuery(runId: string) {
  return queryOptions({
    queryKey: revisionKeys.one(runId),
    queryFn: async () =>
      unwrap(await api.GET('/api/v1/doc-revisions/{runId}', { params: { path: { runId } } })),
    refetchInterval: (query) => (query.state.data?.state === 'running' ? REVISE_POLL_MS : false),
  });
}

export interface StartRevisionVars {
  projectId: string;
  boardId: string;
  path: string;
  startLine: number;
  endLine: number;
  instruction: string;
  expectedHash: string;
}

// The start answer holds what a read leaves out, so it is kept before anything else can fail.
export function startedFrom(
  answer: DocRevision,
  instruction: string,
  startedAt: number,
): StoredRevision {
  const { runId, path, startLine, endLine, hash, original } = answer;
  if (path == null || startLine == null || endLine == null || hash == null || original == null) {
    throw new Error('the start answer is missing the lines');
  }
  return { runId, path, startLine, endLine, hash, original, instruction, startedAt };
}

export function useStartRevision() {
  const client = useQueryClient();
  return useMutation({
    mutationFn: async ({ projectId, boardId, ...body }: StartRevisionVars) => {
      const answer = unwrap(
        await api.POST('/api/v1/projects/{projectId}/boards/{boardId}/docs/revisions', {
          params: { path: { projectId, boardId } },
          body,
        }),
      );
      return { answer, started: startedFrom(answer, body.instruction, Date.now()) };
    },
    // kept here, not in the caller: the dialog may be gone when the answer comes
    onSuccess: ({ answer, started }, { boardId }) => {
      keepRevision(boardId, started);
      client.setQueryData(revisionKeys.one(answer.runId), answer);
    },
  });
}

export function useCancelRevision() {
  const client = useQueryClient();
  return useMutation({
    mutationFn: async (runId: string) => {
      unwrapEmpty(
        await api.DELETE('/api/v1/doc-revisions/{runId}', { params: { path: { runId } } }),
      );
    },
    // the run may have ended first: it is read again either way
    onSettled: () => client.invalidateQueries({ queryKey: revisionKeys.all }),
  });
}
