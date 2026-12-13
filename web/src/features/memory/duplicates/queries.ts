import { queryOptions, useMutation } from '@tanstack/react-query';
import { api, type components } from '../../../shared/api/client';
import { unwrap, unwrapEmpty } from '../../../shared/api/errors';
import { useInvalidate } from '../../../shared/query/useInvalidate';
import { memoryKeys } from '../queries';

export type DuplicateList = components['schemas']['MemoryDuplicateList'];
export type DuplicateCluster = components['schemas']['MemoryDuplicateCluster'];
export type DuplicateEntry = components['schemas']['MemoryDuplicateEntry'];
export type DuplicateRef = components['schemas']['MemoryDuplicateRef'];

// Under the memory prefix, so a change of any entry scans again.
export const duplicateKeys = {
  list: () => [...memoryKeys.all, 'duplicates'] as const,
};

export function duplicatesQuery() {
  return queryOptions({
    queryKey: duplicateKeys.list(),
    queryFn: async () => unwrap(await api.GET('/api/v1/memory/duplicates')),
  });
}

export function ref(entry: DuplicateEntry): DuplicateRef {
  return { id: entry.id, version: entry.version };
}

export function useMergeDuplicates() {
  const changed = useInvalidate(memoryKeys.all);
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
  const changed = useInvalidate(memoryKeys.all);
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
