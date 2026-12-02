import { useInfiniteQuery } from '@tanstack/react-query';
import { useMemo } from 'react';
import { Alert } from '../../shared/ui/Alert';
import { Button } from '../../shared/ui/Button';
import { EmptyState } from '../../shared/ui/EmptyState';
import { Skeleton, SkeletonGroup } from '../../shared/ui/Skeleton';
import { isFiltering, type MemoryFilter } from './filter';
import { sectionsOf } from './group';
import { MemoryRow } from './MemoryRow';
import { RULE_KINDS, useRules } from './useRules';
import { memoryProblem } from './messages';
import { memoryListQuery, type MemorySummary } from './queries';
import { useBoardName, useScopeLabel } from './useScopeLabel';

function isRuleKind(kind: string): boolean {
  return RULE_KINDS.some((known) => known === kind);
}

const EMPTY_HINTS = {
  active: 'Add one with New entry.',
  proposed: 'Proposals of agents wait here for your decision.',
  archived: 'Archived entries stay out of the prompts.',
  rejected: 'Rejected proposals are kept here.',
} as const;

// Entries of a filter by page, the cursor says if more follow; rules load whole, shown first.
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
  const separate = filter.q.trim() === '' && filter.kind === '';
  const rules = useRules(filter, separate);
  const scopeLabel = useScopeLabel();
  const boardName = useBoardName();
  // an entry edited between two pages can come again; the first one counts
  const items = useMemo(() => {
    const seen = new Set<string>();
    const found: MemorySummary[] = [];
    const paged = (list.data?.pages ?? []).flatMap((page) => page.items);
    const left = separate ? paged.filter((item) => !isRuleKind(item.kind)) : paged;
    for (const item of [...(separate ? rules.items : []), ...left]) {
      if (seen.has(item.id)) continue;
      seen.add(item.id);
      found.push(item);
    }
    return found;
  }, [list.data, rules.items, separate]);

  const moreFailed = list.isFetchNextPageError;
  const loadProblem = memoryProblem(list.error ?? rules.error, 'Could not load the memory.');
  const moreProblem = memoryProblem(list.error, 'Could not load more entries.');
  if (list.status === 'pending' || rules.pending) {
    return (
      <SkeletonGroup label="memory entries" className="skeleton-stack">
        <Skeleton variant="block" height="72px" />
        <Skeleton variant="block" height="72px" />
        <Skeleton variant="block" height="72px" />
      </SkeletonGroup>
    );
  }
  if (list.status === 'error' || rules.failed) {
    return (
      <Alert
        tone="danger"
        title={loadProblem ?? 'Could not load.'}
        onRetry={() => {
          void list.refetch();
          if (rules.failed) void rules.refetch();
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
                    scope={scopeLabel(entry)}
                    selected={entry.id === selectedId}
                    onOpen={onOpen}
                  />
                ))}
              </ul>
            </div>
          ))}
        </section>
      ))}
      {moreFailed && <Alert tone="danger" title={moreProblem ?? 'Could not load more entries.'} />}
      {list.hasNextPage && (
        <Button
          type="button"
          className="mem-more"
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
