import { useInfiniteQuery, useQuery } from '@tanstack/react-query';
import { useEffect, useMemo } from 'react';
import { Alert } from '../../shared/ui/Alert';
import { EmptyState } from '../../shared/ui/EmptyState';
import { Skeleton, SkeletonGroup } from '../../shared/ui/Skeleton';
import { isFiltering, searchesAllAreas, type MemoryFilter } from './filter';
import { groupFoldId, sectionFoldId, useFoldedGroups } from './foldedGroups';
import { sectionsOf, type EntryGroup, type Section } from './group';
import { MemoryRow } from './MemoryRow';
import { memoryProblem } from './messages';
import { memoryListQuery, type MemorySummary } from './queries';
import { memoryUsageQuery } from './usage/queries';
import { sortByUse } from './usage/usage';
import { useBoardName } from './useScopeLabel';

const EMPTY_HINTS = {
  active: 'Add one with New entry.',
  proposed: 'Proposals from before agents wrote at once wait here for your decision.',
  archived: 'Archived entries stay out of the prompts.',
  rejected: 'Rejected proposals are kept here.',
} as const;

// Folds what it names; without onToggle it stays open, so a search never hides a hit.
function FoldHeader({
  level,
  label,
  count,
  open,
  onToggle,
}: {
  level: 3 | 4;
  label: string;
  count: number;
  open: boolean;
  onToggle: (() => void) | null;
}) {
  const Heading = level === 3 ? 'h3' : 'h4';
  const text = (
    <>
      <span>{label}</span> <span className="mem-fold-count">({count})</span>
    </>
  );
  return (
    <Heading className={level === 3 ? 'mem-section-title' : 'mem-group-title'}>
      {onToggle === null ? (
        text
      ) : (
        <button type="button" className="mem-fold" aria-expanded={open} onClick={onToggle}>
          {text}
        </button>
      )}
    </Heading>
  );
}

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
  const usage = useQuery(memoryUsageQuery());
  const folds = useFoldedGroups(filter.project === '' ? 'general' : filter.project);
  const boardName = useBoardName();
  const { hasNextPage, isFetching, isFetchNextPageError, fetchNextPage } = list;
  // the page count is a dependency: a page that arrives at once leaves no idle render between
  const pages = list.data?.pages.length ?? 0;
  // no fetch of the next page while any fetch runs: it would cancel a refetch of a live change
  useEffect(() => {
    if (hasNextPage && !isFetching && !isFetchNextPageError) void fetchNextPage();
  }, [hasNextPage, isFetching, isFetchNextPageError, pages, fetchNextPage]);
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
  const searching = filter.q.trim() !== '';
  const everywhere = searchesAllAreas(filter);
  // a search keeps its ranking; the sort by use needs the counts and goes over all rows at once
  const sortingByUse = filter.sort !== '' && !searching;
  if (sortingByUse && hasNextPage && !moreFailed) {
    // sorting a part of the entries would show a wrong order, so it waits for the last page
    return (
      <p className="mem-sort-wait" role="status">
        Loading all entries to sort them by use.
      </p>
    );
  }
  const byUse =
    filter.sort !== '' && !searching && !hasNextPage && usage.data !== undefined
      ? sortByUse(items, usage.data, filter.sort)
      : null;
  const sections = sectionsOf(byUse ?? items, {
    // a search keeps its ranking and the agents filter its newest-first order: no groups
    ranked: searching || filter.agents || byUse !== null,
    boards:
      !everywhere &&
      filter.project !== '' &&
      filter.board === '' &&
      !filter.agents &&
      byUse === null,
    boardLabel: boardName,
  });
  // a search never folds a section; a group without a label never folds either
  const isSectionOpen = (section: Section) =>
    searching || section.title === null || !folds.folded(sectionFoldId(section.id));
  const isGroupOpen = (section: Section, group: EntryGroup) =>
    group.label === '' || !folds.folded(groupFoldId(section.id, group.id));
  // the rows on show in their order; Tab stops on one of them, the open entry's else the first
  const shown = sections.flatMap((section) =>
    isSectionOpen(section)
      ? section.groups.flatMap((group) => (isGroupOpen(section, group) ? group.items : []))
      : [],
  );
  const tabStop = shown.some((entry) => entry.id === selectedId) ? selectedId : shown[0]?.id;
  return (
    <>
      {filter.sort !== '' && !searching && usage.isError && (
        <Alert
          tone="danger"
          title={
            memoryProblem(usage.error, 'Could not load how often entries are used.') ??
            'Could not load.'
          }
          onRetry={() => {
            void usage.refetch();
          }}
        />
      )}
      {sections.map((section) => {
        const sectionId = sectionFoldId(section.id);
        const sectionOpen = isSectionOpen(section);
        return (
          <section key={section.id} className="mem-section" aria-label={section.title ?? undefined}>
            {section.title !== null && (
              <FoldHeader
                level={3}
                label={section.title}
                count={section.groups.reduce((total, group) => total + group.items.length, 0)}
                open={sectionOpen}
                onToggle={
                  searching
                    ? null
                    : () => {
                        folds.toggle(sectionId);
                      }
                }
              />
            )}
            {sectionOpen &&
              section.groups.map((group) => {
                const groupId = groupFoldId(section.id, group.id);
                const open = isGroupOpen(section, group);
                return (
                  <div key={group.id} className="mem-group">
                    {group.label !== '' && (
                      <FoldHeader
                        level={4}
                        label={group.label}
                        count={group.items.length}
                        open={open}
                        onToggle={() => {
                          folds.toggle(groupId);
                        }}
                      />
                    )}
                    {open && (
                      <ul
                        className="mem-rows"
                        aria-label={group.label === '' ? 'Memory entries' : group.label}
                      >
                        {group.items.map((entry) => (
                          <MemoryRow
                            key={entry.id}
                            entry={entry}
                            selected={entry.id === selectedId}
                            tabStop={entry.id === tabStop}
                            showArea={everywhere}
                            usage={
                              usage.data === undefined
                                ? undefined
                                : (usage.data.get(entry.id) ?? null)
                            }
                            onOpen={onOpen}
                          />
                        ))}
                      </ul>
                    )}
                  </div>
                );
              })}
          </section>
        );
      })}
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
