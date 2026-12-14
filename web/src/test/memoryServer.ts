import { BOARD_ID, PROJECT_ID, board } from './boardServer';
import { fakeApi, json, type Handler } from './fakeApi';
import type {
  Memory,
  MemoryGraph,
  MemoryGraphNode,
  MemorySummary,
} from '../features/memory/queries';

export const ENTRY_ID = '0190a0b0-0000-7000-8000-00000000aa01';
export const OTHER_ID = '0190a0b0-0000-7000-8000-00000000aa02';

export function summary(overrides: Partial<MemorySummary> = {}): MemorySummary {
  return {
    id: ENTRY_ID,
    scope: 'global',
    kind: 'rule',
    state: 'active',
    title: 'Use pnpm',
    excerpt: 'Run pnpm install before anything else.',
    summary: 'Run pnpm install before anything else.',
    tags: [],
    always: false,
    origin: 'person',
    updatedAt: 1000,
    version: 3,
    ...overrides,
  };
}

export function entry(overrides: Partial<Memory> = {}): Memory {
  return {
    id: ENTRY_ID,
    scope: 'global',
    kind: 'rule',
    state: 'active',
    title: 'Use pnpm',
    body: 'Run **pnpm** install before anything else.',
    tags: ['tooling'],
    always: false,
    origin: 'person',
    createdAt: 500,
    updatedAt: 1000,
    version: 3,
    ...overrides,
  };
}

export function graphNode(overrides: Partial<MemoryGraphNode> = {}): MemoryGraphNode {
  return {
    id: ENTRY_ID,
    title: 'Use pnpm',
    kind: 'rule',
    scope: 'global',
    state: 'active',
    always: false,
    tags: [],
    ...overrides,
  };
}

export function graphOf(overrides: Partial<MemoryGraph> = {}): MemoryGraph {
  return {
    nodes: [graphNode()],
    edges: [],
    unresolved: 0,
    truncated: false,
    edgesTruncated: false,
    lookupTruncated: false,
    code: [],
    codeTruncated: false,
    ...overrides,
  };
}

export const LIST = '/api/v1/memory';
export const GRAPH = '/api/v1/memory/graph';
export const DETAIL = `/api/v1/memory/${ENTRY_ID}`;
export const COUNTS = '/api/v1/memory/counts';

export function page(items: MemorySummary[], next: string | null = null) {
  return json(200, { items, more: next !== null, next });
}

// Daemon with a project, a board and the memory routes the test sets.
export function memoryServer(routes: Record<string, Handler> = {}) {
  return fakeApi({
    'GET /api/v1/projects': () =>
      json(200, {
        items: [
          { id: PROJECT_ID, key: 'ARC', name: 'Arches', createdAt: 1, updatedAt: 1, version: 1 },
        ],
      }),
    'GET /api/v1/boards': () => json(200, { items: [board()] }),
    [`GET ${LIST}`]: () => page([summary()]),
    [`GET ${COUNTS}`]: () => json(200, { items: [] }),
    [`GET ${GRAPH}`]: () => json(200, graphOf()),
    [`GET ${DETAIL}`]: () => json(200, entry()),
    ...routes,
  });
}

export { BOARD_ID, PROJECT_ID };
