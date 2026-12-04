import { keyMatches, matchesTicket, parseQuery } from './picker';
import type { LayoutEdge } from '../graph/layout';

// Consecutive pairs of the critical path as `from>to`.
export function criticalPairs(path: readonly string[]): Set<string> {
  const pairs = new Set<string>();
  for (let i = 1; i < path.length; i++) pairs.add(`${path[i - 1] ?? ''}>${path[i] ?? ''}`);
  return pairs;
}

// Every key reachable from `key` along edges from dependency to dependent; a cycle ends the walk.
export function dependentsOf(key: string, edges: readonly LayoutEdge[]): Set<string> {
  const next = new Map<string, string[]>();
  for (const edge of edges) {
    const list = next.get(edge.from);
    if (list) list.push(edge.to);
    else next.set(edge.from, [edge.to]);
  }
  const found = new Set<string>();
  const stack = [key];
  for (let current = stack.pop(); current !== undefined; current = stack.pop()) {
    for (const to of next.get(current) ?? []) {
      if (to === key || found.has(to)) continue;
      found.add(to);
      stack.push(to);
    }
  }
  return found;
}

// The first node matching `query`: an exact key, then a key by number, then any text.
export function findNode(
  nodes: readonly { key: string; title: string }[],
  query: string,
): string | null {
  const asked = parseQuery(query);
  if (asked.text === '') return null;
  const found =
    nodes.find((node) => node.key.toLowerCase() === asked.text) ??
    nodes.find((node) => keyMatches(node, asked)) ??
    nodes.find((node) => matchesTicket(node, asked));
  return found?.key ?? null;
}
