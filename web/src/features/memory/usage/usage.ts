import type { MemorySort } from '../filter';
import type { MemorySummary } from '../queries';
import type { MemoryUsage } from './queries';

const DAY = new Intl.DateTimeFormat(undefined, { dateStyle: 'medium' });
const SHORT_DAY = new Intl.DateTimeFormat(undefined, { month: 'short', day: 'numeric' });

// How often and when an entry was used; none means it never was.
export function usageText(usage: MemoryUsage | undefined): string {
  if (usage === undefined) return 'Unused';
  return `${String(usage.count)} ${usage.count === 1 ? 'use' : 'uses'}, last ${DAY.format(usage.lastUsedAt)}`;
}

// The short form a row shows; the full text stays in its tooltip.
export function usageBadge(usage: MemoryUsage | undefined): string {
  if (usage === undefined) return 'Unused';
  return `${String(usage.count)}\u00d7 \u00b7 ${SHORT_DAY.format(usage.lastUsedAt)}`;
}

// What a gap looked in: General, a project by key, a board by name, or anywhere, or what applies.
export function gapScopeLabel(
  scope: string,
  names: { project: (id: string) => string; board: (id: string) => string },
): string {
  if (scope.startsWith('applies:')) return appliesLabel(scope.slice('applies:'.length), names);
  if (scope === 'global') return 'General';
  if (scope.startsWith('project:')) return names.project(scope.slice('project:'.length));
  if (scope.startsWith('board:')) return `Board ${names.board(scope.slice('board:'.length))}`;
  return 'All areas';
}

// Whether a gap looked in a project or one of its boards.
export function gapInProject(
  scope: string,
  projectId: string,
  boardIds: ReadonlySet<string>,
): boolean {
  return scope
    .replace(/^applies:/, '')
    .split('/')
    .some(
      (place) =>
        place === `project:${projectId}` ||
        (place.startsWith('board:') && boardIds.has(place.slice('board:'.length))),
    );
}

function appliesLabel(
  rest: string,
  names: { project: (id: string) => string; board: (id: string) => string },
): string {
  if (rest === 'global') return 'General only';
  const [project, board] = rest.split('/');
  const places = [
    project?.startsWith('project:') ? names.project(project.slice('project:'.length)) : null,
    (board ?? project)?.startsWith('board:')
      ? `board ${names.board((board ?? project ?? '').slice('board:'.length))}`
      : null,
  ].filter((place): place is string => place !== null);
  return `General, ${places.join(' and ')}`;
}

// Never used first, then the longest unused; `least` goes by count first. Ties: oldest change.
export function sortByUse(
  items: readonly MemorySummary[],
  usage: ReadonlyMap<string, MemoryUsage>,
  sort: Exclude<MemorySort, ''>,
): MemorySummary[] {
  const key = (item: MemorySummary) => {
    const used = usage.get(item.id);
    return {
      count: used?.count ?? 0,
      last: used?.lastUsedAt ?? Number.NEGATIVE_INFINITY,
      changed: item.updatedAt,
    };
  };
  return [...items].sort((left, right) => {
    const [a, b] = [key(left), key(right)];
    const order =
      sort === 'least'
        ? [a.count - b.count, a.last - b.last, a.changed - b.changed]
        : [a.last - b.last, a.count - b.count, a.changed - b.changed];
    // -Infinity minus -Infinity is NaN: two entries never used tie
    const first = order.find((step) => step !== 0 && !Number.isNaN(step));
    return first ?? left.id.localeCompare(right.id);
  });
}
