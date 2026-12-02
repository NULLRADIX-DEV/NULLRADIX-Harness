import { useInfiniteQuery } from '@tanstack/react-query';
import { useEffect } from 'react';
import type { MemoryFilter } from './filter';
import { RULES_PAGE, memoryListQuery, type MemorySummary } from './queries';

// A safety stop for the follow-up pages of one kind.
const MAX_PAGES = 20;

export const RULE_KINDS = ['rule', 'constraint'] as const;

// Every entry of one kind in the area: pages go on by the cursor until the daemon has no more.
function useAllOfKind(filter: MemoryFilter, kind: (typeof RULE_KINDS)[number], enabled: boolean) {
  const query = useInfiniteQuery({
    ...memoryListQuery({ ...filter, kind }, RULES_PAGE),
    enabled,
  });
  const { hasNextPage, isFetchingNextPage, isFetchNextPageError, fetchNextPage } = query;
  const pages = query.data?.pages.length ?? 0;
  useEffect(() => {
    if (
      enabled &&
      hasNextPage &&
      !isFetchingNextPage &&
      !isFetchNextPageError &&
      pages < MAX_PAGES
    ) {
      void fetchNextPage();
    }
  }, [enabled, hasNextPage, isFetchingNextPage, isFetchNextPageError, pages, fetchNextPage]);
  return query;
}

// The rules and constraints of an area, loaded completely so they are never behind "Load more".
export function useRules(filter: MemoryFilter, enabled: boolean) {
  const rules = useAllOfKind(filter, 'rule', enabled);
  const constraints = useAllOfKind(filter, 'constraint', enabled);
  const items: MemorySummary[] = [rules, constraints].flatMap(
    (query) => query.data?.pages.flatMap((page) => page.items) ?? [],
  );
  const failed =
    rules.status === 'error' ? rules : constraints.status === 'error' ? constraints : null;
  return {
    items,
    pending: enabled && (rules.status === 'pending' || constraints.status === 'pending'),
    error: failed?.error ?? null,
    failed: failed !== null,
    refetch: () => Promise.all([rules.refetch(), constraints.refetch()]),
  };
}
