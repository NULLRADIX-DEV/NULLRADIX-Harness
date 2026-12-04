import { useInfiniteQuery } from '@tanstack/react-query';
import { useEffect, useMemo } from 'react';
import { Alert } from '../../shared/ui/Alert';
import { EmptyState } from '../../shared/ui/EmptyState';
import { Skeleton, SkeletonGroup } from '../../shared/ui/Skeleton';
import { isFiltering, type MemoryFilter } from './filter';
import { sectionsOf } from './group';
import { MemoryRow } from './MemoryRow';
import { memoryProblem } from './messages';
import { memoryListQuery, type MemorySummary } from './queries';
import { useBoardName } from './useScopeLabel';

const EMPTY_HINTS = {
  active: 'Add one with New entry.',
  proposed: 'Proposals of agents wait here for your decision.',
  archived: 'Archived entries stay out of the prompts.',
  rejected: 'Rejected proposals are kept here.',
} as const;

// Every entry of a filter: the pages follow the cursor of the daemon until it has no more.
export function MemoryList({
  filter,
  selectedId,
  onOpen,
}: {
  filter: MemoryFilter;
  selectedId: string | null;
  onOpen: (id: string) => void;
}) {
  const list = useInfiniteQuery(memoryListQuery(filter));
  const boardName = useBoardName();
  const { hasNextPage, isFetchingNextPage, isFetchNextPageError, fetchNextPage } = list;
  // the page count is a dependency: a page that arrives at once leaves no idle render between
  const pages = list.data?.pages.length ?? 0;
  useEffect(() => {
    if (hasNextPage && !isFetchingNextPage && !isFetchNextPageError) void fetchNextPage();
  }, [hasNextPage, isFetchingNextPage, isFetchNextPageError, pages, fetchNextPage]);
  // an entry edited between two pages can come again; the first one counts
  const items = useMemo(() => {
    const seen = new Set<string>();
    const found: MemorySummary[] = [];
    for (const item of (list.data?.pages ?? []).flatMap((page) => page.items)) {
      if (seen.has(item.id)) continue;
      seen.add(item.id);
      found.push(item);
    }
    return found;
  }, [list.data]);

  const moreFailed = list.isFetchNextPageError;
  const loadProblem = memoryProblem(list.error, 'Could not load the memory.');
  const moreProblem = memoryProblem(list.error, 'Could not load more entries.');
  if (list.status === 'pending') {
    return (
      <SkeletonGroup label="memory entries" className="skeleton-stack">
        <Skeleton variant="block" height="36px" />
        <Skeleton variant="block" height="36px" />
        <Skeleton variant="block" height="36px" />
      </SkeletonGroup>
    );
  }
  // a failed further page keeps the rows it has and says so below them
  if (list.status === 'error' && !moreFailed) {
    return (
      <Alert
        tone="danger"
        title={loadProblem ?? 'Could not load.'}
        onRetry={() => {
          void list.refetch();
        }}
      />
    );
  }
  if (items.length === 0) {
    return (
      <EmptyState
        title={
          isFiltering(filter) ? 'No entries match these filters.' : `No ${filter.state} entries.`
        }
        hint={isFiltering(filter) ? 'Clear a filter to see more.' : EMPTY_HINTS[filter.state]}
      />
    );
  }
  const sections = sectionsOf(items, {
    ranked: filter.q.trim() !== '',
    boards: filter.project !== '' && filter.board === '',
    boardLabel: boardName,
  });
  return (
    <>
      {sections.map((section) => (
        <section key={section.id} className="mem-section" aria-label={section.title ?? undefined}>
          {section.title !== null && <h3 className="mem-section-title">{section.title}</h3>}
          {section.groups.map((group) => (
            <div key={group.id} className="mem-group">
              {group.label !== '' && <h4 className="mem-group-title">{group.label}</h4>}
              <ul
                className="mem-rows"
                aria-label={group.label === '' ? 'Memory entries' : group.label}
              >
                {group.items.map((entry) => (
                  <MemoryRow
                    key={entry.id}
                    entry={entry}
                    selected={entry.id === selectedId}
                    onOpen={onOpen}
                  />
                ))}
              </ul>
            </div>
          ))}
        </section>
      ))}
      {moreFailed && (
        <Alert
          tone="danger"
          title={moreProblem ?? 'Could not load more entries.'}
          onRetry={() => {
            void list.fetchNextPage();
          }}
        />
      )}
    </>
  );
}
