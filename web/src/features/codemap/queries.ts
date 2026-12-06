import { infiniteQueryOptions, queryOptions, useMutation } from '@tanstack/react-query';
import { api, type components } from '../../shared/api/client';
import { unwrap } from '../../shared/api/errors';
import { problemMessage } from '../../shared/api/problemMessage';

export type CodeMap = components['schemas']['CodeMapDto'];
export type RepositoryMap = components['schemas']['RepositoryMapDto'];
export type CodeIndex = components['schemas']['CodeIndexDto'];
export type CodeModule = components['schemas']['CodeModuleDto'];
export type CodeGraph = components['schemas']['CodeGraphDto'];
export type CodeGraphNode = components['schemas']['CodeGraphNodeDto'];
export type CodeGraphEdge = components['schemas']['CodeGraphEdgeDto'];
export type CodeSymbol = components['schemas']['CodeSymbolDto'];
export type CodeSite = components['schemas']['CodeSiteDto'];
export type CodeEntry = components['schemas']['CodeEntryDto'];
export type CodeOutline = components['schemas']['CodeOutlineDto'];
export type CodeOutlineSymbol = components['schemas']['CodeOutlineSymbolDto'];
export type CodeDeps = components['schemas']['CodeDepsDto'];
export type CodeDependency = components['schemas']['CodeDependencyDto'];
export type CodeDirection = components['schemas']['CodeDirectionDto'];

export const MODULES_PAGE = 50;
export const SEARCH_LIMIT = 200;
export const DEPS_LIMIT = 50;
export const DEPS_LIMIT_MAX = 200;

export const codeKeys = {
  all: ['code-map'] as const,
  state: (projectId: string) => [...codeKeys.all, projectId, 'state'] as const,
  // everything that reads the map itself, dropped when the map is built again
  data: (projectId: string) => [...codeKeys.all, projectId, 'data'] as const,
  modules: (projectId: string, repository: string) =>
    [...codeKeys.data(projectId), 'modules', repository] as const,
  graph: (projectId: string, repository: string) =>
    [...codeKeys.data(projectId), 'graph', repository] as const,
  symbols: (projectId: string, repository: string, text: string) =>
    [...codeKeys.data(projectId), 'symbols', repository, text] as const,
  outline: (projectId: string, repository: string, path: string) =>
    [...codeKeys.data(projectId), 'outline', repository, path] as const,
  deps: (
    projectId: string,
    repository: string,
    symbol: string,
    pick: string,
    direction: CodeDirection,
    depth: number,
    limit: number,
  ) =>
    [
      ...codeKeys.data(projectId),
      'deps',
      repository,
      symbol,
      pick,
      direction,
      depth,
      limit,
    ] as const,
};

// The map has no change events: it is read again while it builds.
export const WATCH_MS = 1500;

export function isBuilding(map: CodeMap | undefined): boolean {
  return map?.repositories.some((entry) => entry.map.state === 'indexing') ?? false;
}

export function codeMapQuery(projectId: string, watching = false) {
  return queryOptions({
    queryKey: codeKeys.state(projectId),
    queryFn: async () =>
      unwrap(
        await api.GET('/api/v1/projects/{id}/code-map', { params: { path: { id: projectId } } }),
      ),
    refetchInterval: (query) => (watching || isBuilding(query.state.data) ? WATCH_MS : false),
  });
}

function itemOf<T extends { repository: { name: string } }>(
  items: readonly T[],
  repository: string,
): T {
  const found = items.find((item) => item.repository.name === repository);
  if (found === undefined) throw new Error(`the answer has no repository ${repository}`);
  return found;
}

// Folders by name; the cursor of a page says where the next one starts.
export function modulesQuery(projectId: string, repository: string) {
  return infiniteQueryOptions({
    queryKey: codeKeys.modules(projectId, repository),
    initialPageParam: undefined as string | undefined,
    queryFn: async ({ pageParam }) =>
      itemOf(
        unwrap(
          await api.GET('/api/v1/projects/{id}/code-map/modules', {
            params: {
              path: { id: projectId },
              query: {
                repository,
                limit: MODULES_PAGE,
                ...(pageParam === undefined ? {} : { after: pageParam }),
              },
            },
          }),
        ).items,
        repository,
      ),
    getNextPageParam: (page) => page.next ?? undefined,
  });
}

// The folders of one repository with the references between them, all at once.
export function graphQuery(projectId: string, repository: string) {
  return queryOptions({
    queryKey: codeKeys.graph(projectId, repository),
    queryFn: async () =>
      unwrap(
        await api.GET('/api/v1/projects/{id}/code-map/graph', {
          params: { path: { id: projectId }, query: { repository } },
        }),
      ),
  });
}

export function symbolsQuery(projectId: string, repository: string, text: string) {
  return queryOptions({
    queryKey: codeKeys.symbols(projectId, repository, text),
    queryFn: async () =>
      itemOf(
        unwrap(
          await api.GET('/api/v1/projects/{id}/code-map/symbols', {
            params: { path: { id: projectId }, query: { q: text, limit: SEARCH_LIMIT } },
          }),
        ).items,
        repository,
      ),
  });
}

// A file or a symbol comes whole; the entries of a folder come in pages.
export function outlineQuery(projectId: string, repository: string, path: string) {
  return infiniteQueryOptions({
    queryKey: codeKeys.outline(projectId, repository, path),
    initialPageParam: undefined as string | undefined,
    queryFn: async ({ pageParam }) =>
      itemOf(
        unwrap(
          await api.GET('/api/v1/projects/{id}/code-map/outline', {
            params: {
              path: { id: projectId },
              query: {
                path,
                repository,
                limit: MODULES_PAGE,
                ...(pageParam === undefined ? {} : { after: pageParam }),
              },
            },
          }),
        ).items,
        repository,
      ),
    getNextPageParam: (page) => page.outline?.next ?? undefined,
  });
}

export function depsQuery(
  projectId: string,
  repository: string,
  symbol: string,
  // id of the symbol to take when `symbol` names several, empty for none
  pick: string,
  direction: CodeDirection,
  depth: number,
  limit: number,
) {
  return queryOptions({
    queryKey: codeKeys.deps(projectId, repository, symbol, pick, direction, depth, limit),
    queryFn: async () =>
      itemOf(
        unwrap(
          await api.GET('/api/v1/projects/{id}/code-map/dependencies', {
            params: {
              path: { id: projectId },
              query: {
                symbol,
                direction,
                depth,
                limit,
                ...(pick === '' ? {} : { id: Number(pick) }),
              },
            },
          }),
        ).items,
        repository,
      ),
  });
}

export function useIndexNow(projectId: string) {
  return useMutation({
    mutationFn: async () =>
      unwrap(
        await api.POST('/api/v1/projects/{id}/code-map/index', {
          params: { path: { id: projectId } },
        }),
      ),
  });
}

const MESSAGES = {
  'code-index-needs-person': 'Only the person in the app can ask for a new indexing.',
  'code-repository-missing': 'No board of this project points to a repository yet.',
  'code-symbol-unknown': 'The map has no such symbol. It may have changed; search again.',
  'code-path-unknown': 'The map has no such file, folder or symbol.',
  'project-not-found': 'This project no longer exists.',
};

export function codeProblem(error: unknown, fallback: string): string | null {
  return problemMessage(error, MESSAGES, fallback);
}
