import { queryOptions, useMutation, useQueryClient } from '@tanstack/react-query';
import { api, type components } from '../../shared/api/client';
import { unwrap, unwrapEmpty } from '../../shared/api/errors';
import type { ChangeRegistry } from '../../shared/live/registry';

export type Backups = components['schemas']['BackupsDto'];
export type Backup = components['schemas']['BackupDto'];
export type BackupSettingsInput = components['schemas']['SetBackupSettings'];

export const backupKeys = {
  all: ['backups'] as const,
};

// Settings and the last restore arrive as setting changes; new files do not, and the list polls.
export const backupsLive: ChangeRegistry = {
  setting: [backupKeys.all],
};

const LIST_POLL_MS = 60_000;
const RESTORE_POLL_MS = 1000;

// Whether the restarted daemon reported an outcome newer than the restore asked at `since`.
export function restoreDone(data: Backups | undefined, since: number | null): boolean {
  if (data === undefined || data.restoring) return false;
  return (data.lastRestore?.at ?? 0) >= (since ?? 0);
}

// Polls fast while a restore asked at `since` has no outcome yet.
export function backupsQuery(since: number | null = null) {
  return queryOptions({
    queryKey: backupKeys.all,
    queryFn: async () => unwrap(await api.GET('/api/v1/backups')),
    refetchInterval: (query) =>
      since !== null && !restoreDone(query.state.data, since) ? RESTORE_POLL_MS : LIST_POLL_MS,
  });
}

export function useCreateBackup() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: async () => unwrap(await api.POST('/api/v1/backups')),
    onSettled: () => queryClient.invalidateQueries({ queryKey: backupKeys.all }),
  });
}

export function useSaveBackupSettings() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: async (body: BackupSettingsInput) =>
      unwrap(await api.PUT('/api/v1/settings/backups', { body })),
    onSuccess: (backups) => {
      queryClient.setQueryData(backupKeys.all, backups);
    },
    onSettled: () => queryClient.invalidateQueries({ queryKey: backupKeys.all }),
  });
}

export function useDeleteBackup() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: async (name: string) => {
      unwrapEmpty(await api.DELETE('/api/v1/backups/{name}', { params: { path: { name } } }));
    },
    onSettled: () => queryClient.invalidateQueries({ queryKey: backupKeys.all }),
  });
}

export function useRestoreBackup() {
  return useMutation({
    mutationFn: async (body: { file: string; confirm: string }) =>
      unwrap(await api.POST('/api/v1/backups/restore', { body })),
  });
}

// WebKit reads the object URL after the click returns; revoking it at once cancels the download.
const REVOKE_AFTER_MS = 60_000;

// Fetches the file with the tab key and hands it to the browser as a download.
export async function downloadBackup(name: string): Promise<void> {
  const result = await api.GET('/api/v1/backups/{name}/file', {
    params: { path: { name } },
    parseAs: 'blob',
  });
  const blob = unwrap(result);
  const url = URL.createObjectURL(blob);
  const link = document.createElement('a');
  link.href = url;
  link.download = name;
  document.body.append(link);
  link.click();
  link.remove();
  setTimeout(() => {
    URL.revokeObjectURL(url);
  }, REVOKE_AFTER_MS);
}
