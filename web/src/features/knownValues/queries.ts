import { queryOptions, useQueries, useQuery } from '@tanstack/react-query';
import { api, type components } from '../../shared/api/client';
import { unwrap } from '../../shared/api/errors';
import type { ChangeRegistry } from '../../shared/live/registry';
import { projectsQuery } from '../projects/queries';

export type BoardKnownValues = components['schemas']['BoardKnownValues'];
export type ProjectKnownValues = components['schemas']['ProjectKnownValues'];
export type KnownValues = components['schemas']['KnownValues'];
export type TitledKey = components['schemas']['TitledKeyDto'];

export const knownValueKeys = {
  all: ['known-values'] as const,
  everywhere: () => [...knownValueKeys.all, 'everywhere'] as const,
  board: (boardId: string) => [...knownValueKeys.all, 'board', boardId] as const,
  branches: (boardId: string) => [...knownValueKeys.all, 'branches', boardId] as const,
  project: (projectId: string) => [...knownValueKeys.all, 'project', projectId] as const,
};

// Lists follow tickets, notes, questions and boards; keywords follow the dispatcher and accounts.
export const knownValuesLive: ChangeRegistry = {
  ticket: [knownValueKeys.all],
  note: [knownValueKeys.all],
  question: [knownValueKeys.all],
  board: [knownValueKeys.all],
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

export function branchesQuery(projectId: string, boardId: string) {
  return queryOptions({
    queryKey: knownValueKeys.branches(boardId),
    queryFn: async () =>
      unwrap(
        await api.GET('/api/v1/projects/{projectId}/boards/{boardId}/branches', {
          params: { path: { projectId, boardId } },
        }),
      ).items,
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
  // None while a list is still loading; a failed list adds nothing.
  options: string[] | undefined;
  problem: string | undefined;
  // Titles of ticket and question keys.
  hints?: ReadonlyMap<string, string>;
}

interface Source<T> {
  data: T | undefined;
  isError: boolean;
}

function choices(...sources: Source<readonly string[]>[]): Choices {
  const failed = sources.some((source) => source.isError);
  const loading = sources.some((source) => !source.isError && source.data === undefined);
  return {
    options: loading ? undefined : sources.flatMap((source) => source.data ?? []),
    problem: failed ? KNOWN_VALUES_PROBLEM : undefined,
  };
}

function titled(...sources: Source<readonly TitledKey[]>[]): Choices {
  const keys = sources.map((source) => ({
    isError: source.isError,
    data: source.data?.map((item) => item.key),
  }));
  const hints = new Map(
    sources.flatMap((source) => source.data ?? []).map((i) => [i.key, i.title]),
  );
  return { ...choices(...keys), hints };
}

function picked<T, K extends keyof T>(source: Source<T>, list: K): Source<T[K]> {
  return { isError: source.isError, data: source.data?.[list] };
}

type BoardList = 'labels' | 'assignees' | 'specs' | 'noteLabels';

// One list of what the board holds.
export function useBoardChoices(projectId: string, boardId: string, list: BoardList): Choices {
  const board = useQuery(boardKnownValuesQuery(projectId, boardId));
  return choices(picked(board, list));
}

// Target branches other tickets use, then the branches of the board's repository.
export function useBranchChoices(projectId: string, boardId: string): Choices {
  const board = useQuery(boardKnownValuesQuery(projectId, boardId));
  const branches = useQuery(branchesQuery(projectId, boardId));
  return choices(picked(board, 'targetBranches'), branches);
}

// Labels in use on the board, then the labels the dispatcher reads.
export function useTicketLabelChoices(projectId: string, boardId: string): Choices {
  const board = useQuery(boardKnownValuesQuery(projectId, boardId));
  const everywhere = useQuery(knownValuesQuery());
  return choices(picked(board, 'labels'), picked(everywhere, 'labelKeywords'));
}

export function useQuestionTagChoices(projectId: string): Choices {
  const project = useQuery(projectKnownValuesQuery(projectId));
  return choices(picked(project, 'questionTags'));
}

type KeyList = 'tickets' | 'questions';

// Keys of the project with their titles.
export function useKeyChoices(projectId: string, lists: readonly KeyList[]): Choices {
  const project = useQuery(projectKnownValuesQuery(projectId));
  return titled(...lists.map((list) => picked(project, list)));
}

// Keys of every project with their titles.
export function useEveryKeyChoices(lists: readonly KeyList[]): Choices {
  const projects = useQuery(projectsQuery());
  const values = useQueries({
    queries: (projects.data ?? []).map((project) => projectKnownValuesQuery(project.id)),
  });
  const sources = values.flatMap((value) => lists.map((list) => picked(value, list)));
  const listed: Source<readonly TitledKey[]> = {
    isError: projects.isError,
    data: projects.data === undefined ? undefined : [],
  };
  return titled(listed, ...sources);
}

type KnownList = 'labels' | 'models' | 'efforts' | 'permissionModes' | 'tools';

export function useKnownChoices(list: KnownList): Choices {
  const everywhere = useQuery(knownValuesQuery());
  return choices(picked(everywhere, list));
}
