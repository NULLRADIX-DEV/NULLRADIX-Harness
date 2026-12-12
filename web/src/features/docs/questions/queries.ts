import { queryOptions, useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { useEffect } from 'react';
import { api, type components } from '../../../shared/api/client';
import { ApiProblemError, unwrap, unwrapEmpty } from '../../../shared/api/errors';
import { REVISE_POLL_MS } from '../revise/poll';
import {
  forgetQuestionRun,
  keepQuestionRun,
  useStoredQuestionRun,
  type StoredQuestionRun,
} from './questionStore';

export type QuestionDraft = components['schemas']['QuestionDraftDto'];
export type QuestionDraftState = components['schemas']['QuestionDraftStateDto'];
export type QuestionDraftItem = components['schemas']['QuestionDraftItemDto'];
export type QuestionSource = components['schemas']['QuestionSourceDto'];
export type DroppedQuestion = components['schemas']['DroppedQuestionDto'];

export const questionDraftKeys = {
  all: ['question-drafts'] as const,
  one: (runId: string) => [...questionDraftKeys.all, runId] as const,
};

// The state of one run; while it runs the page asks again every few seconds.
export function questionDraftQuery(runId: string) {
  return queryOptions({
    queryKey: questionDraftKeys.one(runId),
    queryFn: async () =>
      unwrap(await api.GET('/api/v1/question-drafts/{runId}', { params: { path: { runId } } })),
    refetchInterval: (query) => (query.state.data?.state === 'running' ? REVISE_POLL_MS : false),
  });
}

export interface StartQuestionVars {
  projectId: string;
  boardId: string;
  path: string;
  // the title of the document, kept with the run for the page
  title: string;
}

export function useStartQuestionDrafts() {
  const client = useQueryClient();
  return useMutation({
    mutationFn: async ({ projectId, boardId, path }: StartQuestionVars) =>
      unwrap(
        await api.POST('/api/v1/projects/{projectId}/boards/{boardId}/docs/question-drafts', {
          params: { path: { projectId, boardId } },
          body: { path },
        }),
      ),
    // kept here, not in the caller: the dialog may be gone when the answer comes
    onSuccess: (started, { boardId, path, title }) => {
      keepQuestionRun(boardId, { runId: started.runId, path, title, startedAt: Date.now() });
      client.setQueryData(questionDraftKeys.one(started.runId), started);
    },
  });
}

export function useCancelQuestionDraft() {
  const client = useQueryClient();
  return useMutation({
    mutationFn: async (runId: string) => {
      unwrapEmpty(
        await api.DELETE('/api/v1/question-drafts/{runId}', { params: { path: { runId } } }),
      );
    },
    // the run may have ended first: it is read again either way
    onSettled: () => client.invalidateQueries({ queryKey: questionDraftKeys.all }),
  });
}

// A run the daemon does not know or that was cancelled has nothing to show.
export function isGone(error: unknown, run: QuestionDraft | undefined): boolean {
  return (error instanceof ApiProblemError && error.status === 404) || run?.state === 'cancelled';
}

// The run this browser keeps for the board, and how far it has come; null state while it is read.
export interface KeptQuestions extends StoredQuestionRun {
  state: QuestionDraftState | null;
}

export function useKeptQuestions(boardId: string): KeptQuestions | null {
  const stored = useStoredQuestionRun(boardId);
  const run = useQuery({ ...questionDraftQuery(stored?.runId ?? ''), enabled: stored !== null });
  const gone = isGone(run.error, run.data);
  const runId = stored?.runId;
  useEffect(() => {
    if (gone && runId !== undefined) forgetQuestionRun(boardId, runId);
  }, [gone, boardId, runId]);
  if (stored === null || gone) return null;
  return { ...stored, state: run.data?.state ?? null };
}
