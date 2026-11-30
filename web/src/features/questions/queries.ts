import { queryOptions, useMutation, useQueryClient } from '@tanstack/react-query';
import { useCallback } from 'react';
import { api, type components } from '../../shared/api/client';
import { unwrap } from '../../shared/api/errors';
import type { ChangeRegistry } from '../../shared/live/registry';
import { useInvalidate } from '../../shared/query/useInvalidate';
import { isActive, runKeys, type Run } from '../runs/queries';
import { ticketKeys } from '../tickets/queries';

export type Question = components['schemas']['QuestionDto'];
export type QuestionDetail = components['schemas']['QuestionDetailDto'];
export type QuestionState = components['schemas']['QuestionStateDto'];
export type QuestionOption = components['schemas']['OptionDto'];
export type QuestionComment = components['schemas']['QuestionCommentDto'];
export type QuestionCounts = components['schemas']['QuestionCounts'];
export type StateFilter = QuestionState | 'all';

export const questionKeys = {
  all: ['questions'] as const,
  lists: () => [...questionKeys.all, 'list'] as const,
  list: (projectId: string, state: StateFilter) =>
    [...questionKeys.lists(), projectId, state] as const,
  detail: (key: string) => [...questionKeys.all, 'detail', key] as const,
};

// A decision frees or holds tickets, and a ticket's state makes a question ready or waiting.
export const questionsLive: ChangeRegistry = {
  question: [questionKeys.all, ticketKeys.all],
  ticket: [questionKeys.all],
  comment: [questionKeys.all],
};

export function questionsQuery(projectId: string, state: StateFilter) {
  return queryOptions({
    queryKey: questionKeys.list(projectId, state),
    queryFn: async () =>
      unwrap(
        await api.GET('/api/v1/projects/{projectId}/questions', {
          params: { path: { projectId }, query: { state } },
        }),
      ),
  });
}

export function questionQuery(key: string) {
  return queryOptions({
    queryKey: questionKeys.detail(key),
    queryFn: async () =>
      unwrap(
        await api.GET('/api/v1/questions/{questionKey}', {
          params: { path: { questionKey: key } },
        }),
      ),
  });
}

function useQuestionsChanged() {
  const questions = useInvalidate(questionKeys.all);
  const tickets = useInvalidate(ticketKeys.all);
  return useCallback(async () => {
    await Promise.all([questions(), tickets()]);
  }, [questions, tickets]);
}

// Stores the result so the next write starts from its version before the refetch lands.
function useDecision<Vars>(mutationFn: (vars: Vars) => Promise<QuestionDetail>) {
  const queryClient = useQueryClient();
  const changed = useQuestionsChanged();
  return useMutation({
    mutationFn,
    onSuccess: (detail) => {
      queryClient.setQueryData(questionKeys.detail(detail.question.key), detail);
    },
    onSettled: changed,
  });
}

export interface AnswerVars {
  key: string;
  version: number;
  option?: string;
  text?: string;
  reason?: string;
}

export function useAnswerQuestion() {
  return useDecision(async ({ key, ...body }: AnswerVars) =>
    unwrap(
      await api.POST('/api/v1/questions/{questionKey}/answer', {
        params: { path: { questionKey: key } },
        body,
      }),
    ),
  );
}

export interface DecideVars {
  key: string;
  version: number;
  reason?: string;
}

export function useDiscardQuestion() {
  return useDecision(async ({ key, ...body }: DecideVars) =>
    unwrap(
      await api.POST('/api/v1/questions/{questionKey}/discard', {
        params: { path: { questionKey: key } },
        body,
      }),
    ),
  );
}

export function useReopenQuestion() {
  return useDecision(async ({ key, ...body }: DecideVars) =>
    unwrap(
      await api.POST('/api/v1/questions/{questionKey}/reopen', {
        params: { path: { questionKey: key } },
        body,
      }),
    ),
  );
}

type CreateQuestionInput = components['schemas']['CreateQuestion'];

export function useCreateQuestion() {
  const queryClient = useQueryClient();
  const changed = useQuestionsChanged();
  return useMutation({
    mutationFn: async ({ projectId, input }: { projectId: string; input: CreateQuestionInput }) =>
      unwrap(
        await api.POST('/api/v1/projects/{projectId}/questions', {
          params: { path: { projectId } },
          body: input,
        }),
      ),
    onSuccess: (detail) => {
      queryClient.setQueryData(questionKeys.detail(detail.question.key), detail);
    },
    onSettled: changed,
  });
}

type QuestionPatch = Omit<components['schemas']['UpdateQuestion'], 'version'>;

export function useUpdateQuestion() {
  return useDecision(
    async ({ key, version, patch }: { key: string; version: number; patch: QuestionPatch }) =>
      unwrap(
        await api.PATCH('/api/v1/questions/{questionKey}', {
          params: { path: { questionKey: key } },
          body: { version, ...patch },
        }),
      ),
  );
}

interface ListVars {
  key: string;
  version: number;
  keys: string[];
}

export function useSetQuestionTickets() {
  return useDecision(async ({ key, version, keys }: ListVars) =>
    unwrap(
      await api.PUT('/api/v1/questions/{questionKey}/tickets', {
        params: { path: { questionKey: key } },
        body: { version, tickets: keys },
      }),
    ),
  );
}

export function useSetQuestionDependencies() {
  return useDecision(async ({ key, version, keys }: ListVars) =>
    unwrap(
      await api.PUT('/api/v1/questions/{questionKey}/depends', {
        params: { path: { questionKey: key } },
        body: { version, dependsOn: keys },
      }),
    ),
  );
}

export interface QuestionCommentVars {
  key: string;
  body: string;
}

export function useAddQuestionComment() {
  const changed = useQuestionsChanged();
  return useMutation({
    mutationFn: async ({ key, body }: QuestionCommentVars) =>
      unwrap(
        await api.POST('/api/v1/questions/{questionKey}/comments', {
          params: { path: { questionKey: key } },
          body: { body },
        }),
      ),
    onSettled: changed,
  });
}

// Research runs of one question, newest first; run changes refetch them through the runs keys.
export function questionResearchQuery(key: string) {
  return queryOptions({
    queryKey: [...runKeys.all, 'question', key, 'research'] as const,
    queryFn: async (): Promise<Run[]> =>
      unwrap(
        await api.GET('/api/v1/runs', {
          params: { query: { questionKey: key, kind: 'research' } },
        }),
      ).items,
  });
}

// A research run is under way, or ended and waits for the dispatcher to settle it.
export function isResearching(runs: readonly Run[]): boolean {
  return runs.some((run) => isActive(run.status) || run.result?.outcome == null);
}

export function useStartResearch() {
  const changed = useQuestionsChanged();
  const runs = useInvalidate(runKeys.all);
  return useMutation({
    mutationFn: async (key: string) =>
      unwrap(
        await api.POST('/api/v1/questions/{questionKey}/research-runs', {
          params: { path: { questionKey: key } },
        }),
      ),
    onSettled: async () => {
      await Promise.all([changed(), runs()]);
    },
  });
}
