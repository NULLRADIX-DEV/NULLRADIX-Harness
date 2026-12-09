import type { Size, View } from '../markdown/diagramView';
import {
  NODE_HEIGHT,
  NODE_WIDTH,
  arrowPath,
  edgePath,
  straightArrow,
  straightPath,
  type GraphLayout,
  type LayoutEdge,
} from './layout';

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

export type EdgeKind = 'normal' | 'cycle';
export type EdgeRole = 'upstream' | 'downstream' | 'dimmed';

export interface DrawnEdge extends LayoutEdge {
  kind: EdgeKind;
  // a class of the caller; edges of one look merge into one path
  look?: string;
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
    const names = ['graph-edge'];
    if (edge.look) names.push(edge.look);
    if (edge.kind === 'cycle') names.push('is-cycle');
    if (role) names.push(`is-${role}`);
    const className = names.join(' ');
    const group = groups.get(className) ?? { lines: [], heads: [] };
    if (layout.routing === 'free') {
      group.lines.push(straightPath(a, b));
      group.heads.push(straightArrow(a, b));
    } else {
      group.lines.push(edgePath(a, b));
      group.heads.push(arrowPath(b));
    }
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
