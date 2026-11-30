import {
  NODE_HEIGHT,
  NODE_WIDTH,
  arrowPath,
  edgePath,
  type GraphLayout,
  type LayoutEdge,
} from './graphLayout';
import { keyMatches, matchesTicket, parseQuery } from './picker';

// Screen point = graph point * scale + (x, y).
export interface View {
  x: number;
  y: number;
  scale: number;
}

export interface Size {
  w: number;
  h: number;
}

export interface Rect {
  left: number;
  top: number;
  right: number;
  bottom: number;
}

// Below this scale nodes draw as plain boxes without text.
export const DETAIL_SCALE = 0.45;
// More drawn nodes than this draw as plain boxes too; a full node is up to ten elements.
export const DETAIL_NODES = 350;
export const MAX_SCALE = 2;
// Even a stage of a few pixels keeps a scale a later fit can work from.
const MIN_SCALE = 0.001;
export const ZOOM_STEP = 1.25;
const FIT_MARGIN = 24;

export type EdgeKind = 'normal' | 'cycle';
export type EdgeRole = 'upstream' | 'downstream' | 'dimmed';

export interface DrawnEdge extends LayoutEdge {
  kind: EdgeKind;
}

// The smallest scale: the whole graph fits, but never above 100 %.
export function fitView(graph: Size, stage: Size): View {
  if (graph.w <= 0 || graph.h <= 0 || stage.w <= 0 || stage.h <= 0) return { x: 0, y: 0, scale: 1 };
  const scale = Math.min(
    1,
    (stage.w - 2 * FIT_MARGIN) / graph.w,
    (stage.h - 2 * FIT_MARGIN) / graph.h,
  );
  const fitted = Math.max(scale, MIN_SCALE);
  return {
    x: (stage.w - graph.w * fitted) / 2,
    y: (stage.h - graph.h * fitted) / 2,
    scale: fitted,
  };
}

// Zooms by `factor` around a point of the stage, kept between the fit scale and MAX_SCALE.
export function zoomAt(
  view: View,
  factor: number,
  point: { x: number; y: number },
  min: number,
): View {
  const scale = Math.min(MAX_SCALE, Math.max(Math.min(min, 1), view.scale * factor));
  const ratio = scale / view.scale;
  return {
    x: point.x - (point.x - view.x) * ratio,
    y: point.y - (point.y - view.y) * ratio,
    scale,
  };
}

// Centres a graph point at `scale`.
export function centerOn(point: { x: number; y: number }, stage: Size, scale: number): View {
  return { x: stage.w / 2 - point.x * scale, y: stage.h / 2 - point.y * scale, scale };
}

// The visible part of the graph, grown by a quarter screen on each side.
export function cullRect(view: View, stage: Size): Rect {
  const w = stage.w / view.scale;
  const h = stage.h / view.scale;
  const left = -view.x / view.scale;
  const top = -view.y / view.scale;
  return { left: left - w / 4, top: top - h / 4, right: left + 1.25 * w, bottom: top + 1.25 * h };
}

// Whether the screen of `view` lies inside `rect`.
export function covers(rect: Rect, view: View, stage: Size): boolean {
  const left = -view.x / view.scale;
  const top = -view.y / view.scale;
  return (
    rect.left <= left &&
    rect.top <= top &&
    rect.right >= left + stage.w / view.scale &&
    rect.bottom >= top + stage.h / view.scale
  );
}

function overlaps(rect: Rect, left: number, top: number, right: number, bottom: number): boolean {
  return left <= rect.right && right >= rect.left && top <= rect.bottom && bottom >= rect.top;
}

// Keys of the nodes touching `rect`, in the given order.
export function nodesIn(layout: GraphLayout, ids: readonly string[], rect: Rect): string[] {
  return ids.filter((id) => {
    const box = layout.nodes.get(id);
    return box && overlaps(rect, box.x, box.y, box.x + NODE_WIDTH, box.y + NODE_HEIGHT);
  });
}

// How an edge relates to the node under the pointer: towards it, away from it, or not at all.
export function edgeRole(edge: LayoutEdge, hovered: string | null): EdgeRole | null {
  if (hovered === null) return null;
  if (edge.to === hovered) return 'upstream';
  if (edge.from === hovered) return 'downstream';
  return 'dimmed';
}

export function neighboursOf(hovered: string | null, edges: readonly LayoutEdge[]): Set<string> {
  const found = new Set<string>();
  if (hovered === null) return found;
  for (const edge of edges) {
    if (edge.to === hovered) found.add(edge.from);
    if (edge.from === hovered) found.add(edge.to);
  }
  return found;
}

// Consecutive pairs of the critical path as `from>to`.
export function criticalPairs(path: readonly string[]): Set<string> {
  const pairs = new Set<string>();
  for (let i = 1; i < path.length; i++) pairs.add(`${path[i - 1] ?? ''}>${path[i] ?? ''}`);
  return pairs;
}

export interface EdgeGroup {
  className: string;
  lines: string;
  heads: string;
}

// Edges touching `rect`, one merged path per look: a large graph stays a few elements.
export function edgeGroups(
  edges: readonly DrawnEdge[],
  layout: GraphLayout,
  rect: Rect,
  hovered: string | null,
  critical: ReadonlySet<string>,
): EdgeGroup[] {
  const groups = new Map<string, { lines: string[]; heads: string[] }>();
  for (const edge of edges) {
    const a = layout.nodes.get(edge.from);
    const b = layout.nodes.get(edge.to);
    if (!a || !b) continue;
    const left = Math.min(a.x, b.x);
    const right = Math.max(a.x, b.x) + NODE_WIDTH;
    const top = Math.min(a.y, b.y);
    const bottom = Math.max(a.y, b.y) + NODE_HEIGHT;
    if (!overlaps(rect, left, top, right, bottom)) continue;
    const role = edgeRole(edge, hovered);
    const names = ['dep-graph-edge'];
    if (critical.has(`${edge.from}>${edge.to}`)) names.push('is-critical');
    if (edge.kind === 'cycle') names.push('is-cycle');
    if (role) names.push(`is-${role}`);
    const className = names.join(' ');
    const group = groups.get(className) ?? { lines: [], heads: [] };
    group.lines.push(edgePath(a, b));
    group.heads.push(arrowPath(b));
    groups.set(className, group);
  }
  // highlighted edges come last and draw on top
  return [...groups.entries()]
    .map(([className, group]) => ({
      className,
      lines: group.lines.join(' '),
      heads: group.heads.join(' '),
    }))
    .sort((a, b) => rank(a.className) - rank(b.className));
}

function rank(className: string): number {
  if (className.includes('is-dimmed')) return 0;
  if (className.includes('is-upstream') || className.includes('is-downstream')) return 2;
  return 1;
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
