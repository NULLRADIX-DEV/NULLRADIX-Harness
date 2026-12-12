import {
  infiniteQueryOptions,
  queryOptions,
  useMutation,
  useQueryClient,
} from '@tanstack/react-query';
import { api, type components } from '../../../shared/api/client';
import { unwrap } from '../../../shared/api/errors';
import { useInvalidate } from '../../../shared/query/useInvalidate';
import { memoryKeys } from '../queries';

export type VersionSummary = components['schemas']['MemoryVersionSummaryDto'];
export type MemoryVersion = components['schemas']['MemoryVersionDto'];
export type ChangeKind = components['schemas']['MemoryChangeKindDto'];

// Under the memory prefix, so a change of the entry refetches its history too.
export const historyKeys = {
  list: (id: string) => [...memoryKeys.all, 'versions', id] as const,
  one: (id: string, version: number) => [...memoryKeys.all, 'version', id, version] as const,
};

export const VERSION_PAGE = 50;

// Pages follow the `next` cursor of the page before; no `next` ends the history.
export function versionsQuery(id: string) {
  return infiniteQueryOptions({
    queryKey: historyKeys.list(id),
    initialPageParam: undefined as string | undefined,
    queryFn: async ({ pageParam }) =>
      unwrap(
        await api.GET('/api/v1/memory/{id}/versions', {
          params: {
            path: { id },
            query: {
              limit: VERSION_PAGE,
              ...(pageParam === undefined ? {} : { before: pageParam }),
            },
          },
        }),
      ),
    getNextPageParam: (page) => page.next ?? undefined,
  });
}

export function versionQuery(id: string, version: number) {
  return queryOptions({
    queryKey: historyKeys.one(id, version),
    queryFn: async () =>
      unwrap(
        await api.GET('/api/v1/memory/{id}/versions/{version}', {
          params: { path: { id, version } },
        }),
      ),
  });
}

export interface RestoreVars {
  id: string;
  // the version to bring back
  version: number;
  // the version the entry has now
  current: number;
}

// Stores the answer so the next write starts from its version before the refetch lands.
export function useRestoreVersion() {
  const queryClient = useQueryClient();
  const changed = useInvalidate(memoryKeys.all);
  return useMutation({
    mutationFn: async ({ id, version, current }: RestoreVars) =>
      unwrap(
        await api.POST('/api/v1/memory/{id}/versions/{version}/restore', {
          params: { path: { id, version } },
          body: { version: current },
        }),
      ),
    onSuccess: (memory) => {
      queryClient.setQueryData(memoryKeys.detail(memory.id), memory);
    },
    onSettled: changed,
  });
}
