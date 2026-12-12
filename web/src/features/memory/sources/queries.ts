import { queryOptions, useMutation } from '@tanstack/react-query';
import { api, type components } from '../../../shared/api/client';
import { unwrap, unwrapEmpty } from '../../../shared/api/errors';
import type { ChangeRegistry } from '../../../shared/live/registry';
import { useInvalidate } from '../../../shared/query/useInvalidate';
import { memoryKeys } from '../queries';

export type MemorySource = components['schemas']['MemorySourceDto'];
export type MemorySourceKind = components['schemas']['MemorySourceKindDto'];
export type MemorySync = components['schemas']['MemorySyncDto'];
export type MemoryImport = components['schemas']['MemoryImportDto'];
export type MemoryDiscovery = components['schemas']['MemoryDiscoveryDto'];
export type MemoryDiscoveryOrigin = components['schemas']['MemoryDiscoveryOriginDto'];
export type MemoryDiscoveryReport = components['schemas']['MemoryDiscoveryReportDto'];
export type CreateMemorySourceInput = components['schemas']['CreateMemorySource'];

// The import takes at most this many bytes.
export const IMPORT_MAX_BYTES = 64 * 1024 * 1024;

export const memorySourceKeys = {
  all: ['memory-sources'] as const,
  list: () => [...memorySourceKeys.all, 'list'] as const,
};

// A sync writes its outcome onto the source, and the source changes arrive as change events.
export const memorySourcesLive: ChangeRegistry = {
  'memory-source': [memorySourceKeys.all],
};

export function memorySourcesQuery() {
  return queryOptions({
    queryKey: memorySourceKeys.list(),
    queryFn: async () => unwrap(await api.GET('/api/v1/memory/sources')),
  });
}

export function useCreateMemorySource() {
  const invalidate = useInvalidate(memorySourceKeys.all);
  const invalidateEntries = useInvalidate(memoryKeys.all);
  return useMutation({
    mutationFn: async (body: CreateMemorySourceInput) =>
      unwrap(await api.POST('/api/v1/memory/sources', { body })),
    onSettled: async () => {
      await Promise.all([invalidate(), invalidateEntries()]);
    },
  });
}

export function useSyncMemorySource() {
  const invalidate = useInvalidate(memorySourceKeys.all);
  const invalidateEntries = useInvalidate(memoryKeys.all);
  return useMutation({
    mutationFn: async (id: string) =>
      unwrap(await api.POST('/api/v1/memory/sources/{id}/sync', { params: { path: { id } } })),
    onSettled: async () => {
      await Promise.all([invalidate(), invalidateEntries()]);
    },
  });
}

// Off archives the entries of a discovered source; on restores them and approves `approve`.
export function useSwitchMemorySource() {
  const invalidate = useInvalidate(memorySourceKeys.all);
  const invalidateEntries = useInvalidate(memoryKeys.all);
  return useMutation({
    mutationFn: async ({
      id,
      enabled,
      approve,
    }: {
      id: string;
      enabled: boolean;
      approve?: string[] | undefined;
    }) =>
      unwrap(
        await api.PUT('/api/v1/memory/sources/{id}/enabled', {
          params: { path: { id } },
          body: approve === undefined ? { enabled } : { enabled, approve },
        }),
      ),
    onSettled: async () => {
      await Promise.all([invalidate(), invalidateEntries()]);
    },
  });
}

export function useDiscoverMemorySources() {
  const invalidate = useInvalidate(memorySourceKeys.all);
  const invalidateEntries = useInvalidate(memoryKeys.all);
  return useMutation({
    mutationFn: async () => unwrap(await api.POST('/api/v1/memory/sources/discover')),
    onSettled: async () => {
      await Promise.all([invalidate(), invalidateEntries()]);
    },
  });
}

// Deletes the saved switches of found sources; every switch is lost.
export function useResetMemoryDiscovery() {
  const invalidate = useInvalidate(memorySourceKeys.all);
  const invalidateEntries = useInvalidate(memoryKeys.all);
  return useMutation({
    mutationFn: async () => {
      unwrapEmpty(await api.POST('/api/v1/memory/sources/discovery/reset'));
    },
    onSettled: async () => {
      await Promise.all([invalidate(), invalidateEntries()]);
    },
  });
}

export function useDeleteMemorySource() {
  const invalidate = useInvalidate(memorySourceKeys.all);
  return useMutation({
    mutationFn: async ({ id, version }: { id: string; version: number }) => {
      unwrapEmpty(
        await api.DELETE('/api/v1/memory/sources/{id}', {
          params: { path: { id }, query: { version } },
        }),
      );
    },
    onSettled: invalidate,
  });
}

export interface ImportTarget {
  scope: components['schemas']['MemoryScopeDto'];
  project?: string;
  board?: string;
}

export interface ImportFileInput {
  file: File;
  // the file name or the path below the chosen folder
  name: string;
  // none keeps the scopes of an export and puts other files everywhere
  target?: ImportTarget | undefined;
}

// The lists of entries are marked stale once after a whole import, not after each file.
export function useRefreshMemory() {
  return useInvalidate(memoryKeys.all);
}

export function useImportMemory() {
  return useMutation({
    mutationFn: async ({ file, name, target }: ImportFileInput) =>
      unwrap(
        await api.POST('/api/v1/memory/import', {
          params: { query: { ...target, name } },
          // the schema types the document as text, the body is the file itself
          body: '',
          bodySerializer: () => file,
          headers: { 'content-type': 'text/markdown' },
        }),
      ),
  });
}

// WebKit reads the object URL after the click returns; revoking it at once cancels the download.
const REVOKE_AFTER_MS = 60_000;

// Fetches the document with the tab key and hands it to the browser as a download.
export async function downloadMemoryExport(): Promise<void> {
  const result = await api.GET('/api/v1/memory/export', { parseAs: 'blob' });
  const blob = unwrap(result);
  const url = URL.createObjectURL(blob);
  const link = document.createElement('a');
  link.href = url;
  link.download = 'nullradix-memory.md';
  document.body.append(link);
  link.click();
  link.remove();
  setTimeout(() => {
    URL.revokeObjectURL(url);
  }, REVOKE_AFTER_MS);
}
