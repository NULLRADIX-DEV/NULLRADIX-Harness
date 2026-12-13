import type { MemoryKind, MemoryState } from './queries';

export const STATES: readonly MemoryState[] = ['active', 'proposed', 'archived', 'rejected'];

export const STATE_LABELS: Readonly<Record<MemoryState, string>> = {
  active: 'Active',
  proposed: 'Proposed',
  archived: 'Archived',
  rejected: 'Rejected',
};

export const KINDS: readonly MemoryKind[] = [
  'rule',
  'constraint',
  'decision',
  'knowledge',
  'doc',
  'experience',
];

export const KIND_LABELS: Readonly<Record<MemoryKind, string>> = {
  rule: 'Rule',
  constraint: 'Constraint',
  decision: 'Decision',
  knowledge: 'Knowledge',
  doc: 'Doc',
  experience: 'Experience',
  journal: 'Journal',
};

// How the list is ordered: by kind group, or by how little the entries were used.
export type MemorySort = '' | 'unused' | 'least';

export const SORT_LABELS: Readonly<Record<MemorySort, string>> = {
  '': 'Sort: by kind',
  unused: 'Unused first',
  least: 'Least used',
};

export const SORTS: readonly MemorySort[] = ['', 'unused', 'least'];

// What the page filters on; all of it lives in the address.
export interface MemoryFilter {
  q: string;
  state: MemoryState;
  kind: '' | MemoryKind;
  // the area: empty for General (scope global), else the key of a project
  project: string;
  // a board of that project narrows the area; empty for the whole project
  board: string;
  tag: string;
  // only entries an agent wrote, newest change first
  agents: boolean;
  // a search runs over General and every project; without a search the area stays
  all: boolean;
  // the order of the list; the daemon does not take it, the page sorts what it has
  sort: MemorySort;
}

export const NO_FILTER: MemoryFilter = {
  q: '',
  state: 'active',
  kind: '',
  project: '',
  board: '',
  tag: '',
  agents: false,
  all: false,
  sort: '',
};

// Parameters of the address that are not filters, such as the open entry.
export const ENTRY_PARAM = 'entry';

// Parameters of the code view of a project; `view` is `code` while it is open.
export const CODE_PARAMS = ['view', 'repo', 'ct', 'cq', 'cp', 'cs'] as const;

function isState(value: string | null): value is MemoryState {
  return STATES.some((state) => state === value);
}

function isKind(value: string | null): value is MemoryKind {
  return KINDS.some((kind) => kind === value);
}

function isSort(value: string | null): value is MemorySort {
  return SORTS.some((sort) => sort === value);
}

export function readFilter(params: URLSearchParams): MemoryFilter {
  const state = params.get('state');
  const kind = params.get('kind');
  const project = params.get('project') ?? '';
  const sort = params.get('sort');
  return {
    q: params.get('q') ?? '',
    state: isState(state) ? state : 'active',
    kind: isKind(kind) ? kind : '',
    project,
    // a board only means something inside a project
    board: project === '' ? '' : (params.get('board') ?? ''),
    tag: params.get('tag') ?? '',
    agents: params.get('agents') === '1',
    all: params.get('all') === '1',
    sort: isSort(sort) ? sort : '',
  };
}

// The filter written over the filter parameters; every other parameter stays.
export function writeFilter(params: URLSearchParams, filter: MemoryFilter): URLSearchParams {
  const next = new URLSearchParams(params);
  for (const name of ['q', 'state', 'kind', 'tag', 'agents', 'project', 'board', 'all', 'sort'])
    next.delete(name);
  if (filter.q !== '') next.set('q', filter.q);
  if (filter.state !== 'active') next.set('state', filter.state);
  if (filter.kind !== '') next.set('kind', filter.kind);
  if (filter.tag !== '') next.set('tag', filter.tag);
  if (filter.agents) next.set('agents', '1');
  if (filter.project !== '') next.set('project', filter.project);
  if (filter.project !== '' && filter.board !== '') next.set('board', filter.board);
  if (filter.all) next.set('all', '1');
  if (filter.sort !== '') next.set('sort', filter.sort);
  return next;
}

// Project keys are compared without case: an address may spell the key in lower case.
export function sameKey(left: string, right: string): boolean {
  return left.toLowerCase() === right.toLowerCase();
}

// Whether the search runs over every area: only while a search is typed.
export function searchesAllAreas(filter: MemoryFilter): boolean {
  return filter.all && filter.q.trim() !== '';
}

// Whether anything beside the area and the state narrows the list.
export function isFiltering(filter: MemoryFilter): boolean {
  return (
    filter.q.trim() !== '' ||
    filter.kind !== '' ||
    filter.board !== '' ||
    filter.tag.trim() !== '' ||
    filter.agents
  );
}
