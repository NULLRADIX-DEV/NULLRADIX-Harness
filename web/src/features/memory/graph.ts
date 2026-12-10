import { findNode } from '../graph/find';
import type { DrawnEdge } from '../graph/view';
import { KIND_LABELS } from './filter';
import type { MemoryGraph, MemoryGraphNode } from './queries';

// A title has at most 200 UTF-16 units; an input counts the same.
export const ENTRY_SEARCH_MAX = 200;
const TITLE_CHARS = 26;

export type GraphEntryNode = MemoryGraphNode & { key: string };

// The graph as it is drawn: every entry, or only those with a reference in either direction.
export interface ShownGraph {
  nodes: GraphEntryNode[];
  // entries without a reference, shown or not
  loose: number;
}

export function shownGraph(graph: MemoryGraph, hideLoose: boolean): ShownGraph {
  const linked = new Set<string>();
  for (const edge of graph.edges) {
    linked.add(edge.from);
    linked.add(edge.to);
  }
  const all = graph.nodes.map((node) => ({ ...node, key: node.id }));
  return {
    nodes: hideLoose ? all.filter((node) => linked.has(node.key)) : all,
    loose: all.filter((node) => !linked.has(node.key)).length,
  };
}

// A mention is dotted, a link solid.
export function drawnReferences(graph: MemoryGraph): DrawnEdge[] {
  return graph.edges.map((edge) => ({
    from: edge.from,
    to: edge.to,
    kind: 'normal' as const,
    look: edge.kind === 'mention' ? 'is-mention' : 'is-link',
  }));
}

// The title as a box shows it; a cut never splits a surrogate pair.
export function shortTitle(title: string): string {
  const letters = Array.from(title);
  return letters.length > TITLE_CHARS ? `${letters.slice(0, TITLE_CHARS - 3).join('')}...` : title;
}

// Where an entry belongs: General, the key of its project, or a board of it.
export function areaOf(node: MemoryGraphNode): string {
  if (node.scope === 'global') return 'General';
  const project = node.projectKey ?? 'Project';
  return node.scope === 'project' ? project : `${project} board`;
}

export function entryLabel(node: MemoryGraphNode): string {
  const parts = [node.title, KIND_LABELS[node.kind], areaOf(node)];
  if (node.always) parts.push('always');
  if (node.state !== 'active') parts.push(node.state);
  return parts.join(', ');
}

// The entry a search means: the exact title, then the end of one, then the start, then any part.
export function findEntry(nodes: readonly GraphEntryNode[], query: string): string | null {
  return findNode(
    nodes.map((node) => node.key),
    nodes.map((node) => node.title),
    query,
    [' ', '-', '/'],
  );
}
