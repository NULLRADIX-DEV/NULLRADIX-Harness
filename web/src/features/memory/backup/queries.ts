import { queryOptions, useMutation, useQueryClient } from '@tanstack/react-query';
import { api, type components } from '../../../shared/api/client';
import { unwrap } from '../../../shared/api/errors';
import type { ChangeRegistry } from '../../../shared/live/registry';
import { useInvalidate } from '../../../shared/query/useInvalidate';
import { memoryKeys } from '../queries';

export type MemoryBackup = components['schemas']['MemoryBackupDto'];
export type MemoryBackupSettings = components['schemas']['MemoryBackupSettingsDto'];
export type MemoryBackupStatus = components['schemas']['MemoryBackupStatusDto'];
export type MemoryBackupBranches = components['schemas']['MemoryBackupBranchesDto'];

export const memoryBackupKeys = {
  all: ['memory-backup'] as const,
};

// Settings and status are rows of the settings table, so they arrive as setting changes.
export const memoryBackupLive: ChangeRegistry = {
  setting: [memoryBackupKeys.all],
};

const POLL_MS = 5000;

// A waiting or running backup is polled: the debounce ends without an event of its own.
export function memoryBackupQuery() {
  return queryOptions({
    queryKey: memoryBackupKeys.all,
    queryFn: async () => unwrap(await api.GET('/api/v1/memory/backup')),
    refetchInterval: (query) =>
      query.state.data?.status.pending || query.state.data?.status.running ? POLL_MS : false,
  });
}

// Fetches the branches from the remote, so it only runs when the import dialog is open.
export function memoryBackupBranchesQuery(enabled: boolean) {
  return queryOptions({
    queryKey: [...memoryBackupKeys.all, 'branches'] as const,
    queryFn: async () => unwrap(await api.GET('/api/v1/memory/backup/branches')),
    enabled,
    retry: false,
    gcTime: 0,
    staleTime: 0,
  });
}

export function useSaveMemoryBackup() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: async (body: MemoryBackupSettings) =>
      unwrap(await api.PUT('/api/v1/memory/backup', { body })),
    onSuccess: (data) => {
      queryClient.setQueryData(memoryBackupKeys.all, data);
    },
  });
}

export function useRunMemoryBackup() {
  const changed = useInvalidate(memoryBackupKeys.all);
  return useMutation({
    mutationFn: async (anyway: boolean) =>
      unwrap(
        await api.POST('/api/v1/memory/backup/run', {
          params: { query: anyway ? { anyway: true } : {} },
        }),
      ),
    onSettled: changed,
  });
}

export function useImportMemoryBackup() {
  const changed = useInvalidate(memoryKeys.all);
  return useMutation({
    mutationFn: async (branch: string | null) =>
      unwrap(await api.POST('/api/v1/memory/backup/import', { body: { branch } })),
    onSettled: changed,
  });
}
