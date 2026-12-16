import { useInfiniteQuery } from '@tanstack/react-query';
import { useMemo } from 'react';
import { Alert } from '../../shared/ui/Alert';
import { Button } from '../../shared/ui/Button';
import { EmptyState } from '../../shared/ui/EmptyState';
import { Skeleton, SkeletonGroup } from '../../shared/ui/Skeleton';
import { NO_FILTER } from './filter';
import { memoryProblem } from './messages';
import { memoryListQuery, type MemorySummary } from './queries';
import { sourceLabel } from './row';

// Days one page holds; further pages load on request.
export const JOURNAL_PAGE = 60;

// The day log of a project: one row a day, newest first; a day opens in the detail beside it.
export function MemoryJournal({
  project,
  selectedId,
  onOpen,
}: {
  project: string;
  selectedId: string | null;
  onOpen: (id: string) => void;
}) {
  const list = useInfiniteQuery(
    memoryListQuery({ ...NO_FILTER, kind: 'journal', project }, JOURNAL_PAGE),
  );
  // a day is titled by its date, so the titles sort as the days do
  const days = useMemo(() => {
    const seen = new Set<string>();
    const found: MemorySummary[] = [];
    for (const item of (list.data?.pages ?? []).flatMap((page) => page.items)) {
      if (seen.has(item.id)) continue;
      seen.add(item.id);
      found.push(item);
    }
    return found.sort((a, b) => (a.title < b.title ? 1 : a.title > b.title ? -1 : 0));
  }, [list.data]);

  if (list.status === 'pending') {
    return (
      <SkeletonGroup label="journal days" className="skeleton-stack">
        <Skeleton variant="block" height="36px" />
        <Skeleton variant="block" height="36px" />
      </SkeletonGroup>
    );
  }
  if (list.status === 'error' && !list.isFetchNextPageError) {
    return (
      <Alert
        tone="danger"
        title={memoryProblem(list.error, 'Could not load the journal.') ?? 'Could not load.'}
        onRetry={() => {
          void list.refetch();
        }}
      />
    );
  }
  if (days.length === 0) {
    return (
      <EmptyState
        title={`No journal for ${project} yet.`}
        hint="Sessions and runs add lines with memory_journal_append; it never reaches prompts."
      />
    );
  }
  const tabStop = days.some((day) => day.id === selectedId) ? selectedId : days[0]?.id;
  return (
    <>
      <ul className="mem-rows" aria-label={`Journal of ${project}`}>
        {days.map((day) => (
          <li key={day.id}>
            <button
              type="button"
              data-memory-id={day.id}
              tabIndex={day.id === tabStop ? 0 : -1}
              className={day.id === selectedId ? 'mem-row-button on' : 'mem-row-button'}
              aria-current={day.id === selectedId ? 'true' : undefined}
              onClick={() => {
                onOpen(day.id);
              }}
            >
              <span className="mem-row-text" title={day.summary}>
                <span className="mem-row-main">{day.title}</span>{' '}
                <span className="mem-row-muted">{day.summary}</span>
              </span>
              <span className="mem-row-side">
                <span className="mem-row-source">{sourceLabel(day)}</span>
              </span>
            </button>
          </li>
        ))}
      </ul>
      {list.isFetchNextPageError && (
        <Alert
          tone="danger"
          title={
            memoryProblem(list.error, 'Could not load more days.') ?? 'Could not load more days.'
          }
          onRetry={() => {
            void list.fetchNextPage();
          }}
        />
      )}
      {list.hasNextPage && !list.isFetchNextPageError && (
        <Button
          type="button"
          disabled={list.isFetchingNextPage}
          onClick={() => {
            void list.fetchNextPage();
          }}
        >
          {list.isFetchingNextPage ? 'Loading...' : 'Load more'}
        </Button>
      )}
    </>
  );
}
