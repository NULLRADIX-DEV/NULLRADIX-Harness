import {
  KINDS,
  SINCE_VALUES,
  type SearchKind,
  type SearchScope,
  type SearchStatus,
  type Since,
} from './queries';

export const KIND_LABELS: Readonly<Record<SearchKind, string>> = {
  ticket: 'Tickets',
  question: 'Questions',
  note: 'Notes',
  run: 'Runs',
};

export const STATUS_LABELS: Readonly<Record<SearchStatus, string>> = {
  backlog: 'Backlog',
  'in-planning': 'In planning',
  planned: 'Planned',
  'in-progress': 'In progress',
  blocked: 'Blocked',
  done: 'Done',
  'not-needed': 'Not needed',
  open: 'Open',
  answered: 'Answered',
  discarded: 'Discarded',
  promoted: 'Promoted',
  dropped: 'Dropped',
  starting: 'Starting',
  running: 'Running',
  succeeded: 'Succeeded',
  failed: 'Failed',
  cancelled: 'Cancelled',
  'timed-out': 'Timed out',
  lost: 'Lost',
};

export interface StatusGroup {
  label: string;
  values: readonly SearchStatus[];
}

// The statuses of a ticket, of a question or note, and of a run.
export const STATUS_GROUPS: readonly StatusGroup[] = [
  {
    label: 'Ticket',
    values: ['backlog', 'in-planning', 'planned', 'in-progress', 'blocked', 'done', 'not-needed'],
  },
  { label: 'Question or note', values: ['open', 'answered', 'discarded', 'promoted', 'dropped'] },
  {
    label: 'Run',
    values: ['starting', 'running', 'succeeded', 'failed', 'cancelled', 'timed-out', 'lost'],
  },
];

const ALL_STATUSES: readonly SearchStatus[] = STATUS_GROUPS.flatMap((group) => group.values);
const RUN_STATUSES: readonly SearchStatus[] = STATUS_GROUPS[2]?.values ?? [];

export const SINCE_LABELS: Readonly<Record<Since, string>> = {
  '24h': 'Last 24 hours',
  '7d': 'Last 7 days',
  '30d': 'Last 30 days',
};

// What the page searches for; all of it lives in the address.
export interface SearchFilter {
  q: string;
  // empty for every kind
  kinds: readonly SearchKind[];
  // the key of a project
  project: string;
  // the id of a board
  board: string;
  status: readonly SearchStatus[];
  // as typed, separated by commas
  label: string;
  since: '' | Since;
  // days as `YYYY-MM-DD`, in the time of this machine; `to` is the last day included
  from: string;
  to: string;
}

export const NO_FILTER: SearchFilter = {
  q: '',
  kinds: [],
  project: '',
  board: '',
  status: [],
  label: '',
  since: '',
  from: '',
  to: '',
};

const DAY = /^(\d{4})-(\d{2})-(\d{2})$/;

// Midnight of a day as Unix milliseconds, `shift` days later; null for text that is no day.
export function dayStart(day: string, shift = 0): number | null {
  const found = DAY.exec(day);
  if (!found) return null;
  const [year, month, date] = [Number(found[1]), Number(found[2]), Number(found[3])];
  const start = new Date(year, month - 1, date);
  if (start.getMonth() !== month - 1 || start.getDate() !== date) return null;
  return new Date(year, month - 1, date + shift).getTime();
}

function listOf<T extends string>(text: string | null, known: readonly T[]): T[] {
  const wanted = new Set(text?.split(',').map((item) => item.trim()) ?? []);
  return known.filter((item) => wanted.has(item));
}

export function splitLabels(text: string): string[] {
  const labels = text
    .split(',')
    .map((label) => label.trim())
    .filter((label) => label !== '');
  return [...new Set(labels)];
}

export function readFilter(params: URLSearchParams): SearchFilter {
  const since = params.get('since');
  const from = params.get('from') ?? '';
  const to = params.get('to') ?? '';
  const kinds = listOf(params.get('kinds'), KINDS);
  return {
    q: params.get('q') ?? '',
    kinds: kinds.length === KINDS.length ? [] : kinds,
    project: params.get('project') ?? '',
    board: params.get('board') ?? '',
    status: listOf(params.get('status'), ALL_STATUSES),
    label: params.get('label') ?? '',
    since: SINCE_VALUES.find((value) => value === since) ?? '',
    from: dayStart(from) === null ? '' : from,
    to: dayStart(to) === null ? '' : to,
  };
}

const FILTER_PARAMS = ['q', 'kinds', 'project', 'board', 'status', 'label', 'since', 'from', 'to'];

// The filter written over the filter parameters; every other parameter stays.
export function writeFilter(params: URLSearchParams, filter: SearchFilter): URLSearchParams {
  const next = new URLSearchParams(params);
  for (const name of FILTER_PARAMS) next.delete(name);
  if (filter.q !== '') next.set('q', filter.q);
  if (filter.kinds.length > 0 && filter.kinds.length < KINDS.length) {
    next.set('kinds', filter.kinds.join(','));
  }
  if (filter.project !== '') next.set('project', filter.project);
  if (filter.board !== '') next.set('board', filter.board);
  if (filter.status.length > 0) next.set('status', filter.status.join(','));
  if (splitLabels(filter.label).length > 0) next.set('label', filter.label);
  // a range replaces a preset, so only one of them is written
  if (filter.from !== '' || filter.to !== '') {
    if (filter.from !== '') next.set('from', filter.from);
    if (filter.to !== '') next.set('to', filter.to);
  } else if (filter.since !== '') {
    next.set('since', filter.since);
  }
  return next;
}

// Whether anything beside the words narrows the search.
export function isFiltering(filter: SearchFilter): boolean {
  return (
    filter.kinds.length > 0 ||
    filter.project !== '' ||
    filter.board !== '' ||
    filter.status.length > 0 ||
    splitLabels(filter.label).length > 0 ||
    filter.since !== '' ||
    filter.from !== '' ||
    filter.to !== ''
  );
}

export function sameKey(left: string, right: string): boolean {
  return left.toLowerCase() === right.toLowerCase();
}

// The filters as the daemon takes them; a range wins over a preset.
export function scopeOf(filter: SearchFilter, projectId: string): SearchScope {
  const ranged = filter.from !== '' || filter.to !== '';
  return {
    projectId,
    boardId: filter.board,
    status: filter.status,
    label: splitLabels(filter.label),
    since: ranged ? '' : filter.since,
    from: dayStart(filter.from),
    to: dayStart(filter.to, 1),
  };
}

// A log search takes run statuses only; any other status would pick no run.
export function logScope(scope: SearchScope): SearchScope {
  return { ...scope, status: scope.status.filter((status) => RUN_STATUSES.includes(status)) };
}

// The kinds a search looks at.
export function shownKinds(filter: SearchFilter): readonly SearchKind[] {
  return filter.kinds.length === 0 ? KINDS : filter.kinds;
}
