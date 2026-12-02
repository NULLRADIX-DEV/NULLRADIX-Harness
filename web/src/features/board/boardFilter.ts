import { isPriority } from '../tickets/labels';
import type { TicketCard } from '../tickets/queries';

export const FILTER_PARAMS = ['q', 'label', 'priority', 'assignee'] as const;

export interface BoardFilter {
  q: string;
  labels: readonly string[];
  priorities: readonly string[];
  assignees: readonly string[];
}

export const NO_FILTER: BoardFilter = { q: '', labels: [], priorities: [], assignees: [] };

type Match = Pick<TicketCard, 'key' | 'title' | 'labels' | 'priority' | 'assignee'>;

export function isFiltering(filter: BoardFilter): boolean {
  return (
    filter.q.trim() !== '' ||
    filter.labels.length > 0 ||
    filter.priorities.length > 0 ||
    filter.assignees.length > 0
  );
}

function unique(values: readonly string[]): string[] {
  return [...new Set(values.filter((value) => value !== ''))];
}

export function readFilter(params: URLSearchParams): BoardFilter {
  return {
    q: params.get('q') ?? '',
    labels: unique(params.getAll('label')),
    priorities: unique(params.getAll('priority').filter(isPriority)),
    assignees: unique(params.getAll('assignee')),
  };
}

// Writes the filter into a copy of the params; other params stay as they are.
export function writeFilter(params: URLSearchParams, filter: BoardFilter): URLSearchParams {
  const next = new URLSearchParams(params);
  for (const name of FILTER_PARAMS) next.delete(name);
  if (filter.q.trim() !== '') next.set('q', filter.q);
  for (const label of filter.labels) next.append('label', label);
  for (const priority of filter.priorities) next.append('priority', priority);
  for (const assignee of filter.assignees) next.append('assignee', assignee);
  return next;
}

// A card passes when it fits every part set; the values of one part are alternatives.
export function compileFilter(filter: BoardFilter): ((card: Match) => boolean) | null {
  if (!isFiltering(filter)) return null;
  const needle = filter.q.trim().toLowerCase();
  const labels = new Set(filter.labels.map((label) => label.toLowerCase()));
  const priorities = new Set<string>(filter.priorities);
  const assignees = new Set(filter.assignees.map((name) => name.toLowerCase()));
  return (card) => {
    if (priorities.size > 0 && !priorities.has(card.priority)) return false;
    if (assignees.size > 0 && !assignees.has((card.assignee ?? '').toLowerCase())) return false;
    if (labels.size > 0 && !card.labels.some((label) => labels.has(label.toLowerCase()))) {
      return false;
    }
    if (needle === '') return true;
    return (
      card.key.toLowerCase().includes(needle) ||
      card.title.toLowerCase().includes(needle) ||
      card.labels.some((label) => label.toLowerCase().includes(needle))
    );
  };
}

export function filterCards<T extends Match>(cards: readonly T[], filter: BoardFilter): T[] {
  const matches = compileFilter(filter);
  return matches === null ? [...cards] : cards.filter(matches);
}

export interface FilterChoices {
  labels: string[];
  assignees: string[];
}

export function choicesOf(cards: readonly Match[]): FilterChoices {
  const labels = new Set<string>();
  const assignees = new Set<string>();
  for (const card of cards) {
    for (const label of card.labels) labels.add(label);
    if (card.assignee) assignees.add(card.assignee);
  }
  const sorted = (set: Set<string>) => [...set].sort((a, b) => a.localeCompare(b));
  return { labels: sorted(labels), assignees: sorted(assignees) };
}
