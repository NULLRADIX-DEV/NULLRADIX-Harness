import { json, type Handler } from './fakeApi';
import { PROJECT_ID, memoryServer } from './memoryServer';
import type {
  CodeDependency,
  CodeDeps,
  CodeEntry,
  CodeGraph,
  CodeGraphNode,
  CodeIndex,
  CodeModule,
  CodeOutline,
  CodeSite,
  CodeSymbol,
} from '../features/codemap/queries';

export const REPO = { id: '0190a0b0-0000-7000-8000-0000000000b1', name: 'arches' };
export const OTHER_REPO = { id: '0190a0b0-0000-7000-8000-0000000000b2', name: 'bridges' };

const BASE = `/api/v1/projects/${PROJECT_ID}/code-map`;
export const STATE_ROUTE = `GET ${BASE}`;
export const MODULES_ROUTE = `GET ${BASE}/modules`;
export const GRAPH_ROUTE = `GET ${BASE}/graph`;
export const SYMBOLS_ROUTE = `GET ${BASE}/symbols`;
export const OUTLINE_ROUTE = `GET ${BASE}/outline`;
export const DEPS_ROUTE = `GET ${BASE}/dependencies`;
export const INDEX_ROUTE = `POST ${BASE}/index`;

// The value a test expects to exist.
export function found<T>(value: T | null | undefined): T {
  if (value === null || value === undefined) throw new Error('the test expected a value');
  return value;
}

export function index(overrides: Partial<CodeIndex> = {}): CodeIndex {
  return {
    state: 'idle',
    files: 12,
    symbols: 40,
    edges: 90,
    skipped: 0,
    indexedAt: 1_700_000_000_000,
    updatedAt: 1_700_000_000_000,
    commit: '0123456789abcdef',
    lastError: null,
    ...overrides,
  };
}

export function site(overrides: Partial<CodeSite> = {}): CodeSite {
  return {
    id: 1,
    kind: 'function',
    path: 'src/lib.rs',
    line: 10,
    qualifiedName: 'arches::build',
    ...overrides,
  };
}

export function symbol(overrides: Partial<CodeSymbol> = {}): CodeSymbol {
  return {
    ...site(),
    doc: '',
    endLine: 20,
    name: 'build',
    signature: 'fn build()',
    ...overrides,
  };
}

export function module(overrides: Partial<CodeModule> = {}): CodeModule {
  return { folder: 'src', files: 3, symbols: 12, dependsOn: [], ...overrides };
}

export function graphNode(overrides: Partial<CodeGraphNode> = {}): CodeGraphNode {
  return { folder: 'src', files: 3, symbols: 12, ...overrides };
}

// The folder graph of the repository: nodes and edges are given, the rest is empty.
export function graph(overrides: Partial<CodeGraph> = {}): CodeGraph {
  return {
    repository: REPO,
    map: index(),
    nodes: [graphNode()],
    edges: [],
    cycleEdges: [],
    foldersLeftOut: 0,
    edgesLeftOut: 0,
    ...overrides,
  };
}

export function dependency(overrides: Partial<CodeDependency> = {}): CodeDependency {
  return {
    depth: 1,
    end: 'symbol',
    from: site({ id: 2, qualifiedName: 'arches::run', line: 30 }),
    kind: 'calls',
    line: 31,
    resolution: 'exact',
    targetName: 'build',
    to: site(),
    proven: true,
    ...overrides,
  };
}

export function deps(overrides: Partial<CodeDeps> = {}): CodeDeps {
  return {
    outcome: 'found',
    symbol: symbol(),
    candidates: [],
    dependencies: [],
    nameOnly: [],
    more: false,
    nameOnlyMore: false,
    ...overrides,
  };
}

export function folderOutline(entries: CodeEntry[], overrides: Partial<CodeOutline> = {}) {
  return {
    kind: 'folder',
    path: 'src',
    entries,
    symbols: [],
    more: false,
    next: null,
    others: 0,
    ...overrides,
  } satisfies CodeOutline;
}

// One page of an answer for the repository, with the map it was read from.
export function answer(extra: Record<string, unknown>, map: CodeIndex = index()) {
  return json(200, { items: [{ repository: REPO, map, ...extra }] });
}

export function mapOf(map: CodeIndex = index(), omitted = 0) {
  return json(200, {
    project: PROJECT_ID,
    omitted,
    repositories: [{ repository: REPO, map }],
  });
}

// Daemon with a project and the code map routes the test sets; the map is ready and empty.
export function codeMapServer(routes: Record<string, Handler> = {}) {
  return memoryServer({
    [STATE_ROUTE]: () => mapOf(),
    [MODULES_ROUTE]: () => answer({ modules: [module()], more: false, next: null }),
    [GRAPH_ROUTE]: () => json(200, graph()),
    [SYMBOLS_ROUTE]: () => answer({ symbols: [], more: false }),
    [OUTLINE_ROUTE]: () => answer({ outline: folderOutline([]) }),
    [DEPS_ROUTE]: () => answer({ result: deps() }),
    [INDEX_ROUTE]: () => json(202, { repositories: [REPO] }),
    ...routes,
  });
}

export { PROJECT_ID };
