import { queryOptions, useQuery } from '@tanstack/react-query';
import { api, type components } from '../../shared/api/client';
import { unwrap } from '../../shared/api/errors';
import type { ChangeRegistry } from '../../shared/live/registry';

export type BoardKnownValues = components['schemas']['BoardKnownValues'];
export type KnownValues = components['schemas']['KnownValues'];

export const knownValueKeys = {
  all: ['known-values'] as const,
  everywhere: () => [...knownValueKeys.all, 'everywhere'] as const,
  board: (boardId: string) => [...knownValueKeys.all, 'board', boardId] as const,
  project: (projectId: string) => [...knownValueKeys.all, 'project', projectId] as const,
};

// Values come from tickets, notes and questions; the keywords from the dispatcher and accounts.
export const knownValuesLive: ChangeRegistry = {
  ticket: [knownValueKeys.all],
  note: [knownValueKeys.all],
  question: [knownValueKeys.all],
  'dispatcher-config': [knownValueKeys.everywhere()],
  account: [knownValueKeys.everywhere()],
};

export const KNOWN_VALUES_PROBLEM =
  'Known values could not be loaded; any value can still be typed.';

export function knownValuesQuery() {
  return queryOptions({
    queryKey: knownValueKeys.everywhere(),
    queryFn: async () => unwrap(await api.GET('/api/v1/known-values')),
  });
}

export function boardKnownValuesQuery(projectId: string, boardId: string) {
  return queryOptions({
    queryKey: knownValueKeys.board(boardId),
    queryFn: async () =>
      unwrap(
        await api.GET('/api/v1/projects/{projectId}/boards/{boardId}/known-values', {
          params: { path: { projectId, boardId } },
        }),
      ),
  });
}

export function projectKnownValuesQuery(projectId: string) {
  return queryOptions({
    queryKey: knownValueKeys.project(projectId),
    queryFn: async () =>
      unwrap(
        await api.GET('/api/v1/projects/{projectId}/known-values', {
          params: { path: { projectId } },
        }),
      ),
  });
}

export interface Choices {
  // None until every list is loaded.
  options: string[] | undefined;
  problem: string | undefined;
}

function choices(failed: boolean, ...lists: (readonly string[] | undefined)[]): Choices {
  if (failed) return { options: [], problem: KNOWN_VALUES_PROBLEM };
  const loaded = lists.filter((list) => list !== undefined);
  return {
    options: loaded.length === lists.length ? loaded.flat() : undefined,
    problem: undefined,
  };
}

type BoardList = 'labels' | 'assignees' | 'targetBranches' | 'noteLabels';

// One list of what the board holds.
export function useBoardChoices(projectId: string, boardId: string, list: BoardList): Choices {
  const board = useQuery(boardKnownValuesQuery(projectId, boardId));
  return choices(board.isError, board.data?.[list]);
}

// Labels in use on the board, then the labels the dispatcher reads.
export function useTicketLabelChoices(projectId: string, boardId: string): Choices {
  const board = useQuery(boardKnownValuesQuery(projectId, boardId));
  const everywhere = useQuery(knownValuesQuery());
  return choices(
    board.isError || everywhere.isError,
    board.data?.labels,
    everywhere.data?.labelKeywords,
  );
}

export function useQuestionTagChoices(projectId: string): Choices {
  const project = useQuery(projectKnownValuesQuery(projectId));
  return choices(project.isError, project.data?.questionTags);
}

type KnownList = 'labels' | 'models' | 'permissionModes';

export function useKnownChoices(list: KnownList): Choices {
  const everywhere = useQuery(knownValuesQuery());
  return choices(everywhere.isError, everywhere.data?.[list]);
}
