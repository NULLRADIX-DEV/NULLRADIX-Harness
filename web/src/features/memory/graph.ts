import { findNode } from '../graph/find';
import type { DrawnEdge } from '../graph/view';
import { KIND_LABELS } from './filter';
import { linkLabel } from './code/queries';
import type { MemoryGraph, MemoryGraphNode } from './queries';

// A title has at most 200 UTF-16 units; an input counts the same.
export const ENTRY_SEARCH_MAX = 200;
const TITLE_CHARS = 26;

export type GraphEntryNode = MemoryGraphNode & { key: string; node: 'entry' };

// A file or symbol that entries link to; entries that link the same code meet at one node.
export interface GraphCodeNode {
  key: string;
  node: 'code';
  repository: string;
  kind: 'file' | 'symbol';
  path: string;
  symbol: string | null;
  missing: boolean;
  changed: boolean;
}

export type GraphItem = GraphEntryNode | GraphCodeNode;

export interface GraphLine {
  from: string;
  to: string;
  look: string;
}

// The graph as it is drawn: every entry, or only those with a reference in either direction.
export interface ShownGraph {
  nodes: GraphItem[];
  lines: GraphLine[];
  // entries without a reference, shown or not
  loose: number;
  // code nodes in the graph, shown or not
  code: number;
}

function codeKey(repository: string, path: string, symbol: string | null): string {
  return `code:${JSON.stringify([repository, path, symbol])}`;
}

// The code nodes of the links and a line from each entry to the code it links to.
function codeOf(graph: MemoryGraph): { nodes: GraphCodeNode[]; lines: GraphLine[] } {
  const nodes = new Map<string, GraphCodeNode>();
  const lines = new Map<string, GraphLine>();
  for (const link of graph.code) {
    const symbol = link.symbol ?? null;
    const key = codeKey(link.repository, link.path, symbol);
    const known = nodes.get(key);
    const changed = link.changedAt != null;
    if (known === undefined) {
      nodes.set(key, {
        key,
        node: 'code',
        repository: link.repository,
        kind: link.kind,
        path: link.path,
        symbol,
        missing: link.missing,
        changed,
      });
    } else {
      known.missing ||= link.missing;
      known.changed ||= changed;
    }
    lines.set(`${link.entry} ${key}`, { from: link.entry, to: key, look: 'is-code' });
  }
  return { nodes: [...nodes.values()], lines: [...lines.values()] };
}

// A mention is dotted, a link solid; a line to code has its own look.
export function shownGraph(graph: MemoryGraph, hideLoose: boolean, showCode: boolean): ShownGraph {
  const references: GraphLine[] = graph.edges.map((edge) => ({
    from: edge.from,
    to: edge.to,
    look: edge.kind === 'mention' ? 'is-mention' : 'is-link',
  }));
  const code = codeOf(graph);
  const lines = showCode ? [...references, ...code.lines] : references;
  const linked = new Set<string>();
  for (const line of lines) {
    linked.add(line.from);
    linked.add(line.to);
  }
  const entries: GraphEntryNode[] = graph.nodes.map((node) => ({
    ...node,
    key: node.id,
    node: 'entry',
  }));
  const kept = hideLoose ? entries.filter((node) => linked.has(node.key)) : entries;
  const nodes: GraphItem[] = showCode ? [...kept, ...code.nodes] : kept;
  return {
    nodes,
    lines,
    loose: entries.filter((node) => !linked.has(node.key)).length,
    code: code.nodes.length,
  };
}

export function drawnLines(lines: readonly GraphLine[]): DrawnEdge[] {
  return lines.map((line) => ({
    from: line.from,
    to: line.to,
    kind: 'normal' as const,
    look: line.look,
  }));
}

// What a code node shows: the symbol or the file, and where it lives.
export function codeLabel(node: GraphCodeNode): string {
  const parts = [linkLabel(node), node.kind === 'symbol' ? 'Symbol' : 'File', node.repository];
  if (node.missing) parts.push('gone');
  else if (node.changed) parts.push('changed');
  return parts.join(', ');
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
export function findEntry(nodes: readonly GraphItem[], query: string): string | null {
  const entries = nodes.filter((node): node is GraphEntryNode => node.node === 'entry');
  return findNode(
    entries.map((node) => node.key),
    entries.map((node) => node.title),
    query,
    [' ', '-', '/'],
  );
}
