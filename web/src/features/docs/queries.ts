import { queryOptions } from '@tanstack/react-query';
import { api, type components } from '../../shared/api/client';
import { unwrap } from '../../shared/api/errors';
import type { ChangeRegistry } from '../../shared/live/registry';

export type DocList = components['schemas']['DocListDto'];
export type DocItem = components['schemas']['DocDto'];
export type DocFile = components['schemas']['DocFileDto'];
export type DocSection = components['schemas']['DocSectionDto'];
export type DocGroup = components['schemas']['DocGroupDto'];
export type DocSource = components['schemas']['DocSourceDto'];

export const docKeys = {
  all: ['docs'] as const,
  list: (boardId: string) => [...docKeys.all, 'list', boardId] as const,
  // the newest time of the file is part of the key, so a changed document is read again
  file: (boardId: string, path: string, modifiedAt: number) =>
    [...docKeys.all, 'file', boardId, path, modifiedAt] as const,
};

// A board or repository change moves where the documents come from.
export const docsLive: ChangeRegistry = {
  doc: [docKeys.all],
  board: [docKeys.all],
  repository: [docKeys.all],
};

export function docsQuery(projectId: string, boardId: string) {
  return queryOptions({
    queryKey: docKeys.list(boardId),
    queryFn: async () =>
      unwrap(
        await api.GET('/api/v1/projects/{projectId}/boards/{boardId}/docs', {
          params: { path: { projectId, boardId } },
        }),
      ),
  });
}

export function docFileQuery(projectId: string, boardId: string, path: string, modifiedAt: number) {
  return queryOptions({
    queryKey: docKeys.file(boardId, path, modifiedAt),
    queryFn: async () =>
      unwrap(
        await api.GET('/api/v1/projects/{projectId}/boards/{boardId}/docs/file', {
          params: { path: { projectId, boardId }, query: { path } },
        }),
      ),
    // the text of the same document stays until the changed one is there
    placeholderData: (previous, previousQuery) =>
      previousQuery?.queryKey[2] === boardId && previousQuery.queryKey[3] === path
        ? previous
        : undefined,
  });
}
