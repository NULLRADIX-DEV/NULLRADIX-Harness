import { findNode } from '../graph/find';
import type { LayoutEdge } from '../graph/layout';
import { charCount, lastChars } from './folderGraph';
import type { DrawnEdge } from '../graph/view';
import type { CodeDependency, CodeDeps, CodeSite } from './queries';

const NAME_CHARS = 26;
// A qualified name has at most 1000 characters, each at most two UTF-16 units of an input length.
export const SYMBOL_SEARCH_MAX = 2 * 1000;

export interface SymbolNode {
  key: string;
  site: CodeSite;
  // the symbol the references were asked for
  asked: boolean;
  // an all-exact path joins it to the asked symbol
  proven: boolean;
}

export interface SymbolGraph {
  nodes: SymbolNode[];
  edges: DrawnEdge[];
  // the layout needs the edges without those closing a cycle
  layoutEdges: LayoutEdge[];
  // references leading to no symbol of the repository; only the list shows them
  outside: number;
}

interface Link {
  from: string;
  to: string;
  // no reference between the two was matched exactly
  byName: boolean;
}

// The name as a box shows it: the end stays, the front gives way.
export function shortName(name: string): string {
  if (charCount(name) <= NAME_CHARS) return name;
  return `...${lastChars(name, NAME_CHARS - '...'.length)}`;
}

function keyOf(site: CodeSite): string {
  return String(site.id);
}

// Edges closing a cycle, found by one walk in node order: linear in nodes and edges.
function cycleEdges(keys: readonly string[], links: readonly Link[]): Set<Link> {
  const out = new Map<string, Link[]>(keys.map((key) => [key, []]));
  for (const link of links) out.get(link.from)?.push(link);
  const state = new Map<string, 'open' | 'done'>();
  const closing = new Set<Link>();
  for (const root of keys) {
    if (state.has(root)) continue;
    state.set(root, 'open');
    const stack: { key: string; next: number }[] = [{ key: root, next: 0 }];
    while (stack.length > 0) {
      const top = stack[stack.length - 1];
      if (top === undefined) break;
      const link = out.get(top.key)?.[top.next];
      if (link === undefined) {
        state.set(top.key, 'done');
        stack.pop();
        continue;
      }
      top.next += 1;
      const seen = state.get(link.to);
      if (seen === 'open') closing.add(link);
      else if (seen === undefined) {
        state.set(link.to, 'open');
        stack.push({ key: link.to, next: 0 });
      }
    }
  }
  return closing;
}

// The asked symbol and its references; as in the folder map, an arrow leaves what is used.
export function symbolGraph(found: CodeDeps): SymbolGraph {
  const asked = found.symbol;
  if (asked == null) return { nodes: [], edges: [], layoutEdges: [], outside: 0 };
  const nodes = new Map<string, SymbolNode>();
  const links = new Map<string, Link>();
  const node = (site: CodeSite, proven: boolean) => {
    const key = keyOf(site);
    const known = nodes.get(key);
    if (known === undefined) nodes.set(key, { key, site, asked: false, proven });
    else known.proven ||= proven;
    return key;
  };
  const link = (from: string, to: string, byName: boolean) => {
    if (from === to) return;
    const id = `${from}>${to}`;
    const known = links.get(id);
    if (known === undefined) links.set(id, { from, to, byName });
    else known.byName &&= byName;
  };
  nodes.set(keyOf(asked), { key: keyOf(asked), site: asked, asked: true, proven: true });
  let outside = 0;
  const add = (dependency: CodeDependency, to: CodeSite) => {
    const user = node(dependency.from, dependency.proven);
    const used = node(to, dependency.proven);
    link(used, user, dependency.resolution !== 'exact' || dependency.end === 'name-only');
  };
  for (const dependency of found.dependencies) {
    if (dependency.to == null) outside += 1;
    else add(dependency, dependency.to);
  }
  // a call on a value of unknown type may or may not reach the asked symbol
  for (const caller of found.nameOnly) add(caller, asked);
  const all = [...links.values()];
  const closing = cycleEdges([...nodes.keys()], all);
  return {
    nodes: [...nodes.values()],
    edges: all.map((each) => ({
      from: each.from,
      to: each.to,
      kind: closing.has(each) ? ('cycle' as const) : ('normal' as const),
      ...(each.byName ? { look: 'cm-by-name' } : {}),
    })),
    layoutEdges: all
      .filter((each) => !closing.has(each))
      .map((each) => ({ from: each.from, to: each.to })),
    outside,
  };
}

// The symbol a search means: the whole name, then its last parts, then its start, then any part.
export function findSymbol(nodes: readonly SymbolNode[], query: string): string | null {
  return findNode(
    nodes.map((node) => node.key),
    nodes.map((node) => node.site.qualifiedName),
    query,
    ['::', '.', '/'],
  );
}
