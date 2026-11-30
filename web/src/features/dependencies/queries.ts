import { keepPreviousData, queryOptions } from '@tanstack/react-query';
import { api, type components } from '../../shared/api/client';
import { unwrap } from '../../shared/api/errors';
import type { ChangeRegistry } from '../../shared/live/registry';

export type DependencyGraph = components['schemas']['DependencyGraphDto'];
export type GraphNode = components['schemas']['GraphNodeDto'];
export type GraphEdge = components['schemas']['GraphEdgeDto'];

export type GraphScope =
  | { kind: 'ticket'; key: string }
  | { kind: 'spec'; spec: string }
  | { kind: 'board'; boardId: string };

export interface GraphScopeOption {
  label: string;
  scope: GraphScope;
}

export function scopeKey(scope: GraphScope): string {
  if (scope.kind === 'ticket') return `ticket:${scope.key}`;
  if (scope.kind === 'spec') return `spec:${scope.spec}`;
  return `board:${scope.boardId}`;
}

export const graphKeys = {
  all: ['dependency-graph'] as const,
  graph: (projectId: string, scope: GraphScope, includeDone: boolean) =>
    [...graphKeys.all, projectId, scopeKey(scope), includeDone] as const,
};

// Ticket changes move nodes and edges; board renames show in external nodes.
export const dependenciesLive: ChangeRegistry = {
  ticket: [graphKeys.all],
  board: [graphKeys.all],
};

function scopeQuery(scope: GraphScope) {
  if (scope.kind === 'ticket') return { ticketKey: scope.key };
  if (scope.kind === 'spec') return { spec: scope.spec };
  return { boardId: scope.boardId };
}

// A refetch keeps the last graph on screen; zoom and position stay.
export function dependencyGraphQuery(projectId: string, scope: GraphScope, includeDone: boolean) {
  return queryOptions({
    queryKey: graphKeys.graph(projectId, scope, includeDone),
    queryFn: async () =>
      unwrap(
        await api.GET('/api/v1/projects/{projectId}/dependency-graph', {
          params: { path: { projectId }, query: { ...scopeQuery(scope), includeDone } },
        }),
      ),
    placeholderData: keepPreviousData,
  });
}
