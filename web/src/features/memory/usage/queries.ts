import { queryOptions, useMutation } from '@tanstack/react-query';
import { api, type components } from '../../../shared/api/client';
import { unwrap, unwrapEmpty } from '../../../shared/api/errors';
import { useInvalidate } from '../../../shared/query/useInvalidate';
import { memoryKeys } from '../queries';

export type MemoryUsage = components['schemas']['MemoryUsageDto'];
export type MemoryGap = components['schemas']['MemoryGapDto'];

// Under the memory prefix, so a change of any entry reads the counts again.
export const usageKeys = {
  usage: () => [...memoryKeys.all, 'usage'] as const,
  gaps: () => [...memoryKeys.all, 'gaps'] as const,
};

// The use of every entry that was used by entry id; an entry that is not in it was never used.
export function memoryUsageQuery() {
  return queryOptions({
    queryKey: usageKeys.usage(),
    queryFn: async () => {
      const list = unwrap(await api.GET('/api/v1/memory/usage'));
      return new Map(list.items.map((item) => [item.entryId, item]));
    },
  });
}

export function memoryGapsQuery() {
  return queryOptions({
    queryKey: usageKeys.gaps(),
    queryFn: async () => unwrap(await api.GET('/api/v1/memory/gaps')).items,
  });
}

export interface GapVars {
  query: string;
  scope: string;
}

export function useDismissGap() {
  const changed = useInvalidate(usageKeys.gaps());
  return useMutation({
    mutationFn: async ({ query, scope }: GapVars) => {
      unwrapEmpty(await api.DELETE('/api/v1/memory/gaps', { params: { query: { query, scope } } }));
    },
    onSettled: changed,
  });
}

export function useClearGaps() {
  const changed = useInvalidate(usageKeys.gaps());
  return useMutation({
    mutationFn: async () => unwrap(await api.POST('/api/v1/memory/gaps/clear')),
    onSettled: changed,
  });
}
