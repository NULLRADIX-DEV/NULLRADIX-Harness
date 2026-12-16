import { queryOptions, useMutation, useQueryClient } from '@tanstack/react-query';
import { api, type components } from '../../../shared/api/client';
import { unwrap, unwrapEmpty } from '../../../shared/api/errors';
import { useInvalidate } from '../../../shared/query/useInvalidate';
import { memoryKeys } from '../queries';

export type DuplicateList = components['schemas']['MemoryDuplicateList'];
export type DuplicateCluster = components['schemas']['MemoryDuplicateCluster'];
export type DuplicateEntry = components['schemas']['MemoryDuplicateEntry'];
export type DuplicateRef = components['schemas']['MemoryDuplicateRef'];

// Outside the memory prefix: a change of one entry must not start a scan of all of them.
export const duplicateKeys = {
  list: () => ['memory-duplicates'] as const,
};

export function duplicatesQuery() {
  return queryOptions({
    queryKey: duplicateKeys.list(),
    queryFn: async () => unwrap(await api.GET('/api/v1/memory/duplicates')),
    staleTime: Infinity,
    refetchOnWindowFocus: false,
  });
}

// Scans again though no entry changed; the plain read repeats a scan that was cut short.
export function useScanDuplicates() {
  const client = useQueryClient();
  return useMutation({
    mutationFn: async () =>
      unwrap(await api.GET('/api/v1/memory/duplicates', { params: { query: { force: true } } })),
    onSuccess: (data) => {
      client.setQueryData(duplicateKeys.list(), data);
    },
  });
}

export function ref(entry: DuplicateEntry): DuplicateRef {
  return { id: entry.id, version: entry.version };
}

// An action changes entries and the groups alike.
function useActionDone() {
  const entries = useInvalidate(memoryKeys.all);
  const groups = useInvalidate(duplicateKeys.list());
  return () => {
    void entries();
    void groups();
  };
}

export function useMergeDuplicates() {
  const changed = useActionDone();
  return useMutation({
    mutationFn: async (vars: { keeper: DuplicateEntry; others: readonly DuplicateEntry[] }) =>
      unwrap(
        await api.POST('/api/v1/memory/duplicates/merge', {
          body: { keeper: ref(vars.keeper), others: vars.others.map(ref) },
        }),
      ),
    onSettled: changed,
  });
}

export function useLiftDuplicates() {
  const changed = useActionDone();
  return useMutation({
    mutationFn: async (vars: { source: DuplicateEntry; others: readonly DuplicateEntry[] }) =>
      unwrap(
        await api.POST('/api/v1/memory/duplicates/lift', {
          body: { source: ref(vars.source), others: vars.others.map(ref) },
        }),
      ),
    onSettled: changed,
  });
}

export function useDismissDuplicates() {
  const changed = useInvalidate(duplicateKeys.list());
  return useMutation({
    mutationFn: async (entries: readonly DuplicateEntry[]) => {
      unwrapEmpty(
        await api.POST('/api/v1/memory/duplicates/dismiss', {
          body: { ids: entries.map((entry) => entry.id) },
        }),
      );
    },
    onSettled: changed,
  });
}
