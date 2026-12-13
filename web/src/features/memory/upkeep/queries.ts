import { queryOptions, useMutation, useQueryClient } from '@tanstack/react-query';
import { api, type components } from '../../../shared/api/client';
import { unwrap } from '../../../shared/api/errors';
import { useInvalidate } from '../../../shared/query/useInvalidate';
import { duplicateKeys } from '../duplicates/queries';
import { memoryKeys } from '../queries';

export type Consolidation = components['schemas']['MemoryConsolidation'];
export type ConsolidationReport = components['schemas']['MemoryConsolidationReport'];
export type UpkeepEntry = components['schemas']['MemoryUpkeepEntry'];

// Under the memory prefix, so a change of any entry reads the findings again.
export const upkeepKeys = {
  all: () => [...memoryKeys.all, 'consolidation'] as const,
};

export function consolidationQuery() {
  return queryOptions({
    queryKey: upkeepKeys.all(),
    queryFn: async () => unwrap(await api.GET('/api/v1/memory/consolidation')),
  });
}

export function useSwitchConsolidation() {
  const changed = useInvalidate(upkeepKeys.all());
  return useMutation({
    mutationFn: async (enabled: boolean) =>
      unwrap(await api.PUT('/api/v1/memory/consolidation/settings', { body: { enabled } })),
    onSettled: changed,
  });
}

// A run changes descriptions, so entries and duplicates read again as well.
export function useRunConsolidation() {
  const entries = useInvalidate(memoryKeys.all);
  const groups = useInvalidate(duplicateKeys.list());
  return useMutation({
    mutationFn: async () => unwrap(await api.POST('/api/v1/memory/consolidation/run')),
    onSettled: () => {
      void entries();
      void groups();
    },
  });
}

export interface ReviewVars {
  id: string;
  version: number;
  // Unix milliseconds in the future; none clears the date
  reviewAt?: number;
}

export function useReviewMemory() {
  const queryClient = useQueryClient();
  const changed = useInvalidate(memoryKeys.all);
  return useMutation({
    mutationFn: async ({ id, version, reviewAt }: ReviewVars) =>
      unwrap(
        await api.POST('/api/v1/memory/{id}/review', {
          params: { path: { id } },
          body: reviewAt === undefined ? { version } : { version, reviewAt },
        }),
      ),
    onSuccess: (memory) => {
      queryClient.setQueryData(memoryKeys.detail(memory.id), memory);
    },
    onSettled: changed,
  });
}
