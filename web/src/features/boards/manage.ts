import { queryOptions, useMutation } from '@tanstack/react-query';
import { useCallback } from 'react';
import { api, type components } from '../../shared/api/client';
import { unwrap } from '../../shared/api/errors';
import type { ChangeRegistry } from '../../shared/live/registry';
import { useInvalidate } from '../../shared/query/useInvalidate';
import { ticketKeys } from '../tickets/queries';
import { boardKeys, type Board } from './queries';

export type BoardDeleted = components['schemas']['BoardDeleted'];
export type Runner = components['schemas']['RunnerDto'];
export type Repository = components['schemas']['RepositoryDto'];

export const machineKeys = {
  runners: ['runners'] as const,
  repositories: ['repositories'] as const,
};

// A checkout bound by a board changes the repository and the board list.
export const machinesLive: ChangeRegistry = {
  runner: [machineKeys.runners],
  repository: [machineKeys.repositories, boardKeys.all],
};

export function runnersQuery() {
  return queryOptions({
    queryKey: machineKeys.runners,
    queryFn: async () => unwrap(await api.GET('/api/v1/runners')).items,
  });
}

export function repositoriesQuery() {
  return queryOptions({
    queryKey: machineKeys.repositories,
    queryFn: async () => unwrap(await api.GET('/api/v1/repositories')).items,
  });
}

export interface CreateBoardVars {
  projectId: string;
  name: string;
}

export function useCreateBoard() {
  const invalidate = useInvalidate(boardKeys.all);
  return useMutation({
    mutationFn: async ({ projectId, name }: CreateBoardVars) =>
      unwrap(
        await api.POST('/api/v1/projects/{projectId}/boards', {
          params: { path: { projectId } },
          body: { name },
        }),
      ),
    onSettled: invalidate,
  });
}

export interface RenameBoardVars {
  board: Board;
  name: string;
}

export function useRenameBoard() {
  const invalidate = useInvalidate(boardKeys.all);
  return useMutation({
    mutationFn: async ({ board, name }: RenameBoardVars) =>
      unwrap(
        await api.PATCH('/api/v1/projects/{projectId}/boards/{boardId}', {
          params: { path: { projectId: board.projectId, boardId: board.id } },
          body: { name, version: board.version },
        }),
      ),
    onSettled: invalidate,
  });
}

export interface DeleteBoardVars {
  board: Board;
  deleteOpenTickets: boolean;
}

// Deleting a board also refreshes the ticket lists.
export function useDeleteBoard() {
  const boards = useInvalidate(boardKeys.all);
  const tickets = useInvalidate(ticketKeys.all);
  const invalidate = useCallback(async () => {
    await Promise.all([boards(), tickets()]);
  }, [boards, tickets]);
  return useMutation({
    mutationFn: async ({ board, deleteOpenTickets }: DeleteBoardVars) =>
      unwrap(
        await api.DELETE('/api/v1/projects/{projectId}/boards/{boardId}', {
          params: {
            path: { projectId: board.projectId, boardId: board.id },
            query: { version: board.version, deleteOpenTickets },
          },
        }),
      ),
    onSettled: invalidate,
  });
}

export interface SetRepositoryVars {
  board: Board;
  runnerId: string;
  path: string;
}

export function useSetBoardRepository() {
  const boards = useInvalidate(boardKeys.all);
  const repositories = useInvalidate(machineKeys.repositories);
  const invalidate = useCallback(async () => {
    await Promise.all([boards(), repositories()]);
  }, [boards, repositories]);
  return useMutation({
    mutationFn: async ({ board, runnerId, path }: SetRepositoryVars) =>
      unwrap(
        await api.PUT('/api/v1/projects/{projectId}/boards/{boardId}/repository', {
          params: { path: { projectId: board.projectId, boardId: board.id } },
          body: { runnerId, path, version: board.version },
        }),
      ),
    onSettled: invalidate,
  });
}

export function useClearBoardRepository() {
  const invalidate = useInvalidate(boardKeys.all);
  return useMutation({
    mutationFn: async (board: Board) =>
      unwrap(
        await api.DELETE('/api/v1/projects/{projectId}/boards/{boardId}/repository', {
          params: {
            path: { projectId: board.projectId, boardId: board.id },
            query: { version: board.version },
          },
        }),
      ),
    onSettled: invalidate,
  });
}
