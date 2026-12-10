import {
  infiniteQueryOptions,
  queryOptions,
  useMutation,
  useQueryClient,
} from '@tanstack/react-query';
import { api, type components } from '../../shared/api/client';
import { unwrap, unwrapEmpty } from '../../shared/api/errors';
import type { ChangeRegistry } from '../../shared/live/registry';
import { useInvalidate } from '../../shared/query/useInvalidate';
import { NO_FILTER, searchesAllAreas, type MemoryFilter } from './filter';

export type Memory = components['schemas']['MemoryDto'];
export type MemorySummary = components['schemas']['MemorySummaryDto'];
export type MemoryKind = components['schemas']['MemoryKindDto'];
export type MemoryState = components['schemas']['MemoryStateDto'];
export type MemoryScope = components['schemas']['MemoryScopeDto'];
export type CreateMemoryInput = components['schemas']['CreateMemory'];
export type UpdateMemoryInput = Omit<components['schemas']['UpdateMemory'], 'version'>;

// The most the daemon sends in one page; the list takes every page of the area.
export const PAGE_SIZE = 500;
// Enough to tell the nav count from "99+"
const COUNT_LIMIT = 100;

type ListRequest = ReturnType<typeof listQuery>;
type GraphRequest = ReturnType<typeof graphRequest>;
export type MemoryGraph = components['schemas']['MemoryGraphDto'];
export type MemoryGraphNode = components['schemas']['MemoryGraphNode'];
export type MemoryGraphEdge = components['schemas']['MemoryGraphEdge'];

export const memoryKeys = {
  all: ['memory'] as const,
  lists: () => [...memoryKeys.all, 'list'] as const,
  // the request the daemon gets, so filters that ask the same thing share one list
  list: (request: ListRequest) => [...memoryKeys.lists(), request] as const,
  counts: (state: MemoryState) => [...memoryKeys.all, 'counts', state] as const,
  graph: (request: GraphRequest) => [...memoryKeys.all, 'graph', request] as const,
  detail: (id: string) => [...memoryKeys.all, 'detail', id] as const,
  proposed: () => [...memoryKeys.all, 'proposed'] as const,
  proposedIn: (project: string, board: string) =>
    [...memoryKeys.all, 'proposed-in', project, board] as const,
};

// Deleting a board or a project deletes its entries; lists and area counts share the prefix.
export const memoryLive: ChangeRegistry = {
  memory: [memoryKeys.all],
  board: [memoryKeys.all],
  project: [memoryKeys.all],
};

// The filter as the daemon takes it: General is global scope; a search in all areas names none.
function listQuery(filter: MemoryFilter, limit: number) {
  const q = filter.q.trim();
  return {
    limit,
    ...(q === '' ? {} : { q }),
    // the agents filter asks for the origin agent; the daemon lists the newest change first
    ...(filter.agents ? { origin: 'agent' as const } : {}),
    ...narrowing(filter, searchesAllAreas(filter)),
  };
}

// What narrows the entries besides search words: state, kind, tag and the area.
function narrowing(filter: MemoryFilter, everywhere: boolean) {
  const tag = filter.tag.trim().toLowerCase();
  return {
    state: filter.state,
    ...(filter.kind === '' ? {} : { kind: filter.kind }),
    ...(tag === '' ? {} : { tag }),
    ...(!everywhere && filter.project === '' ? { scope: 'global' as const } : {}),
    ...(!everywhere && filter.project !== '' && filter.board === ''
      ? { project: filter.project }
      : {}),
    ...(!everywhere && filter.project !== '' && filter.board !== '' ? { board: filter.board } : {}),
  };
}

// The graph takes the area, state, kind and tag of the page; it has no search words.
function graphRequest(filter: MemoryFilter) {
  return narrowing(filter, false);
}

// The entries of an area and what their texts refer to, newest change first.
export function memoryGraphQuery(filter: MemoryFilter) {
  const request = graphRequest(filter);
  return queryOptions({
    queryKey: memoryKeys.graph(request),
    queryFn: async () =>
      unwrap(await api.GET('/api/v1/memory/graph', { params: { query: request } })),
  });
}

// Pages follow the `next` cursor of the page before; no `next` ends the list.
export function memoryListQuery(filter: MemoryFilter, limit = PAGE_SIZE) {
  const request = listQuery(filter, limit);
  return infiniteQueryOptions({
    queryKey: memoryKeys.list(request),
    initialPageParam: undefined as string | undefined,
    queryFn: async ({ pageParam }) =>
      unwrap(
        await api.GET('/api/v1/memory', {
          params: {
            query: {
              ...request,
              ...(pageParam === undefined ? {} : { before: pageParam }),
            },
          },
        }),
      ),
    getNextPageParam: (page) => page.next ?? undefined,
  });
}

// Entries of a state by project key, General under ''; an area without entries is not in it.
export function memoryCountsQuery(state: MemoryState) {
  return queryOptions({
    queryKey: memoryKeys.counts(state),
    queryFn: async () => {
      const counts = unwrap(
        await api.GET('/api/v1/memory/counts', { params: { query: { state } } }),
      );
      return new Map(counts.items.map((item) => [item.projectKey ?? '', item.count]));
    },
  });
}

export function memoryQuery(id: string) {
  return queryOptions({
    queryKey: memoryKeys.detail(id),
    queryFn: async () => unwrap(await api.GET('/api/v1/memory/{id}', { params: { path: { id } } })),
  });
}

// Proposals waiting for the person: the count of one page, a full page counts as more than the cap.
export function proposedQuery() {
  return queryOptions({
    queryKey: memoryKeys.proposed(),
    queryFn: async () => {
      const page = unwrap(
        await api.GET('/api/v1/memory', {
          params: { query: { state: 'proposed', limit: COUNT_LIMIT } },
        }),
      );
      return page.more ? COUNT_LIMIT : page.items.length;
    },
  });
}

// Proposals of one area: the same count as above for General or a project, or one board of it.
export function proposedInQuery(project: string, board: string) {
  return queryOptions({
    queryKey: memoryKeys.proposedIn(project, board),
    queryFn: async () => {
      const page = unwrap(
        await api.GET('/api/v1/memory', {
          params: {
            query: listQuery({ ...NO_FILTER, state: 'proposed', project, board }, COUNT_LIMIT),
          },
        }),
      );
      return page.more ? COUNT_LIMIT : page.items.length;
    },
  });
}

// Stores the answer so the next write starts from its version before the refetch lands.
function useWrite<Vars>(
  mutationFn: (vars: Vars) => Promise<Memory>,
  onFailure?: (error: unknown) => void,
) {
  const queryClient = useQueryClient();
  const changed = useInvalidate(memoryKeys.all);
  return useMutation({
    mutationFn,
    onSuccess: (memory) => {
      queryClient.setQueryData(memoryKeys.detail(memory.id), memory);
    },
    // runs also when the component that started the write is gone
    ...(onFailure === undefined ? {} : { onError: onFailure }),
    onSettled: changed,
  });
}

export function useCreateMemory() {
  return useWrite(async (input: CreateMemoryInput) =>
    unwrap(await api.POST('/api/v1/memory', { body: input })),
  );
}

export interface UpdateVars {
  id: string;
  version: number;
  patch: UpdateMemoryInput;
}

export function useUpdateMemory() {
  return useWrite(async ({ id, version, patch }: UpdateVars) =>
    unwrap(
      await api.PATCH('/api/v1/memory/{id}', {
        params: { path: { id } },
        body: { ...patch, version },
      }),
    ),
  );
}

export interface DecideVars {
  id: string;
  version: number;
  note?: string;
}

export function useConfirmMemory() {
  return useWrite(async ({ id, ...body }: DecideVars) =>
    unwrap(await api.POST('/api/v1/memory/{id}/confirm', { params: { path: { id } }, body })),
  );
}

export function useRejectMemory() {
  return useWrite(async ({ id, ...body }: DecideVars) =>
    unwrap(await api.POST('/api/v1/memory/{id}/reject', { params: { path: { id } }, body })),
  );
}

export interface VersionVars {
  id: string;
  version: number;
}

export function useArchiveMemory() {
  return useWrite(async ({ id, version }: VersionVars) =>
    unwrap(
      await api.POST('/api/v1/memory/{id}/archive', {
        params: { path: { id } },
        body: { version },
      }),
    ),
  );
}

export function useRestoreMemory(onFailure?: (error: unknown) => void) {
  return useWrite(
    async ({ id, version }: VersionVars) =>
      unwrap(
        await api.POST('/api/v1/memory/{id}/restore', {
          params: { path: { id } },
          body: { version },
        }),
      ),
    onFailure,
  );
}

export function useDeleteMemory() {
  const queryClient = useQueryClient();
  const changed = useInvalidate(memoryKeys.all);
  return useMutation({
    mutationFn: async ({ id, version }: VersionVars) => {
      unwrapEmpty(
        await api.DELETE('/api/v1/memory/{id}', {
          params: { path: { id }, query: { version } },
        }),
      );
    },
    onSuccess: (_none, { id }) => {
      queryClient.removeQueries({ queryKey: memoryKeys.detail(id) });
    },
    onSettled: changed,
  });
}
