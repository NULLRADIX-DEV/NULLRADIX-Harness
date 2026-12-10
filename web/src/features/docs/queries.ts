import { queryOptions, useMutation, useQueryClient, type QueryClient } from '@tanstack/react-query';
import { api, type components } from '../../shared/api/client';
import { ApiProblemError, unwrap } from '../../shared/api/errors';
import type { ChangeRegistry } from '../../shared/live/registry';

export type DocList = components['schemas']['DocListDto'];
export type DocItem = components['schemas']['DocDto'];
export type DocFile = components['schemas']['DocFileDto'];
export type DocSection = components['schemas']['DocSectionDto'];
export type DocGroup = components['schemas']['DocGroupDto'];
export type DocSource = components['schemas']['DocSourceDto'];
export type DocSearch = components['schemas']['DocSearchDto'];
export type DocHit = components['schemas']['DocHitDto'];
export type WriteSectionInput = components['schemas']['WriteSection'];

export const docKeys = {
  all: ['docs'] as const,
  list: (boardId: string) => [...docKeys.all, 'list', boardId] as const,
  // the newest time of the file is part of the key, so a changed document is read again
  file: (boardId: string, path: string, modifiedAt: number) =>
    [...docKeys.all, 'file', boardId, path, modifiedAt] as const,
  search: (boardId: string, q: string) => [...docKeys.all, 'search', boardId, q] as const,
};

// The most hits the daemon sends for one search.
export const SEARCH_HITS_MAX = 100;

// How often the open docs page reads the list again while it is shown.
export const DOCS_REFRESH_MS = 15_000;

// Only the docs page asks for this; a file edited on disk makes no change the feed reports.
export const DOCS_WATCH = {
  refetchOnMount: 'always',
  refetchInterval: DOCS_REFRESH_MS,
  refetchIntervalInBackground: false,
} as const;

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

export function docSearchQuery(projectId: string, boardId: string, q: string) {
  return queryOptions({
    queryKey: docKeys.search(boardId, q),
    queryFn: async () =>
      unwrap(
        await api.GET('/api/v1/projects/{projectId}/boards/{boardId}/docs/search', {
          params: { path: { projectId, boardId }, query: { q } },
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

// The daemon refused a section write because the document changed since it was read.
export function isDocChanged(error: unknown): error is ApiProblemError {
  return error instanceof ApiProblemError && error.code === 'doc-changed';
}

// Puts a document the daemon just answered with into the caches, so the page shows it at once.
function storeFile(queryClient: QueryClient, boardId: string, data: DocFile) {
  queryClient.setQueryData(docKeys.file(boardId, data.path, data.modifiedAt), data);
  queryClient.setQueryData<DocList>(docKeys.list(boardId), (list) =>
    list === undefined
      ? list
      : {
          ...list,
          items: list.items.map((item) =>
            item.path === data.path
              ? { ...item, modifiedAt: data.modifiedAt, title: data.title }
              : item,
          ),
        },
  );
}

// Reads the document again now, whatever the caches hold, and shows it.
export async function reloadDocFile(
  queryClient: QueryClient,
  projectId: string,
  boardId: string,
  path: string,
): Promise<DocFile> {
  const data = unwrap(
    await api.GET('/api/v1/projects/{projectId}/boards/{boardId}/docs/file', {
      params: { path: { projectId, boardId }, query: { path } },
    }),
  );
  storeFile(queryClient, boardId, data);
  await queryClient.invalidateQueries({ queryKey: docKeys.list(boardId) });
  return data;
}

export type WriteSectionVars = WriteSectionInput & { projectId: string; boardId: string };

export function useWriteSection() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: async ({ projectId, boardId, ...body }: WriteSectionVars) =>
      unwrap(
        await api.PUT('/api/v1/projects/{projectId}/boards/{boardId}/docs/section', {
          params: { path: { projectId, boardId } },
          body,
        }),
      ),
    onSuccess: (data, { boardId }) => {
      storeFile(queryClient, boardId, data);
    },
    // a refused write means the document is newer than the list shows
    onSettled: (_data, _error, { boardId }) =>
      queryClient.invalidateQueries({ queryKey: docKeys.list(boardId) }),
  });
}
