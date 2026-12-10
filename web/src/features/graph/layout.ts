// Layered layout as in legacy: longest-path layers, four barycenter sweeps, near-linear time.

export interface LayoutEdge {
  from: string;
  to: string;
}

export interface NodeBox {
  x: number;
  y: number;
  layer: number;
  order: number;
}

export interface GraphLayout {
  nodes: ReadonlyMap<string, NodeBox>;
  width: number;
  height: number;
  // layered: curves from the right of a node to the left of the next; free: straight lines
  routing: 'layered' | 'free';
}

export const NODE_WIDTH = 230;
export const NODE_HEIGHT = 64;
// Space between the border of a node and its text.
export const NODE_INSET = 16;
export const GAP_X = 56;
export const GAP_Y = 26;
export const PADDING = 16;
const SWEEPS = 4;

// Edges must be free of cycles; edges with an unknown end or to themselves are skipped.
export function layoutGraph(ids: readonly string[], edges: readonly LayoutEdge[]): GraphLayout {
  const preds = new Map<string, string[]>(ids.map((id) => [id, []]));
  const succs = new Map<string, string[]>(ids.map((id) => [id, []]));
  for (const edge of edges) {
    const into = preds.get(edge.to);
    const out = succs.get(edge.from);
    if (!into || !out || edge.from === edge.to) continue;
    into.push(edge.from);
    out.push(edge.to);
  }
  const layerOf = layers(ids, preds, succs);
  const rows: string[][] = [];
  for (const id of ids) {
    const layer = layerOf.get(id) ?? 0;
    while (rows.length <= layer) rows.push([]);
    rows[layer]?.push(id);
  }
  for (let sweep = 0; sweep < SWEEPS; sweep++) {
    if (sweep % 2 === 0) {
      for (let i = 1; i < rows.length; i++) rows[i] = byBarycenter(rows[i], rows[i - 1], preds);
    } else {
      for (let i = rows.length - 2; i >= 0; i--)
        rows[i] = byBarycenter(rows[i], rows[i + 1], succs);
    }
  }
  const tallest = Math.max(0, ...rows.map((row) => row.length));
  const nodes = new Map<string, NodeBox>();
  rows.forEach((row, layer) => {
    const offset = ((tallest - row.length) * (NODE_HEIGHT + GAP_Y)) / 2;
    row.forEach((id, order) => {
      nodes.set(id, {
        x: PADDING + layer * (NODE_WIDTH + GAP_X),
        y: PADDING + offset + order * (NODE_HEIGHT + GAP_Y),
        layer,
        order,
      });
    });
  });
  return {
    nodes,
    width: rows.length ? 2 * PADDING + rows.length * NODE_WIDTH + (rows.length - 1) * GAP_X : 0,
    height: tallest ? 2 * PADDING + tallest * NODE_HEIGHT + (tallest - 1) * GAP_Y : 0,
    routing: 'layered',
  };
}

// Cubic curve from the right edge of the dependency to the left edge of the dependent.
export function edgePath(from: NodeBox, to: NodeBox): string {
  const x1 = from.x + NODE_WIDTH;
  const y1 = from.y + NODE_HEIGHT / 2;
  const x2 = to.x;
  const y2 = to.y + NODE_HEIGHT / 2;
  const bend = Math.max(24, Math.abs(x2 - x1) / 2);
  return `M ${String(x1)} ${String(y1)} C ${String(x1 + bend)} ${String(y1)}, ${String(x2 - bend)} ${String(y2)}, ${String(x2)} ${String(y2)}`;
}

// Arrow head at the dependent; every curve arrives there heading right.
export function arrowPath(to: NodeBox): string {
  const x = to.x;
  const y = to.y + NODE_HEIGHT / 2;
  return `M ${String(x)} ${String(y)} L ${String(x - 8)} ${String(y - 4)} L ${String(x - 8)} ${String(y + 4)} Z`;
}

const ARROW_LENGTH = 8;
const ARROW_HALF_WIDTH = 4;

function round(value: number): string {
  return String(Math.round(value * 10) / 10);
}

// Where the line from the middle of `box` towards `other` leaves the box.
function borderPoint(box: NodeBox, other: NodeBox): { x: number; y: number } {
  const cx = box.x + NODE_WIDTH / 2;
  const cy = box.y + NODE_HEIGHT / 2;
  const dx = other.x + NODE_WIDTH / 2 - cx;
  const dy = other.y + NODE_HEIGHT / 2 - cy;
  const reach = Math.min(
    dx === 0 ? Infinity : NODE_WIDTH / 2 / Math.abs(dx),
    dy === 0 ? Infinity : NODE_HEIGHT / 2 / Math.abs(dy),
  );
  // two boxes on one spot have no direction; the line stays in the middle
  return Number.isFinite(reach) ? { x: cx + dx * reach, y: cy + dy * reach } : { x: cx, y: cy };
}

// Straight line between the borders of two boxes, for a graph without layers.
export function straightPath(from: NodeBox, to: NodeBox): string {
  const a = borderPoint(from, to);
  const b = borderPoint(to, from);
  return `M ${round(a.x)} ${round(a.y)} L ${round(b.x)} ${round(b.y)}`;
}

// Arrow head on the border of `to`, along the line from `from`.
export function straightArrow(from: NodeBox, to: NodeBox): string {
  const tip = borderPoint(to, from);
  const start = borderPoint(from, to);
  const dx = tip.x - start.x;
  const dy = tip.y - start.y;
  const length = Math.hypot(dx, dy);
  if (length === 0) return '';
  const ux = dx / length;
  const uy = dy / length;
  const bx = tip.x - ux * ARROW_LENGTH;
  const by = tip.y - uy * ARROW_LENGTH;
  return `M ${round(tip.x)} ${round(tip.y)} L ${round(bx - uy * ARROW_HALF_WIDTH)} ${round(by + ux * ARROW_HALF_WIDTH)} L ${round(bx + uy * ARROW_HALF_WIDTH)} ${round(by - ux * ARROW_HALF_WIDTH)} Z`;
}

// Longest path from a source in topological order; nodes left in a cycle stay at 0.
function layers(
  ids: readonly string[],
  preds: ReadonlyMap<string, readonly string[]>,
  succs: ReadonlyMap<string, readonly string[]>,
): Map<string, number> {
  const indegree = new Map(ids.map((id) => [id, preds.get(id)?.length ?? 0]));
  const layer = new Map(ids.map((id) => [id, 0]));
  const queue = ids.filter((id) => indegree.get(id) === 0);
  // the loop also visits what it pushes
  for (const id of queue) {
    const own = layer.get(id) ?? 0;
    for (const next of succs.get(id) ?? []) {
      layer.set(next, Math.max(layer.get(next) ?? 0, own + 1));
      const left = (indegree.get(next) ?? 0) - 1;
      indegree.set(next, left);
      if (left === 0) queue.push(next);
    }
  }
  return layer;
}

// Sorts a layer by the mean place of its neighbours in the reference layer; lone ones keep theirs.
function byBarycenter(
  row: readonly string[] | undefined,
  reference: readonly string[] | undefined,
  neighbours: ReadonlyMap<string, readonly string[]>,
): string[] {
  const at = new Map((reference ?? []).map((id, index) => [id, index]));
  const keyed = (row ?? []).map((id, index) => {
    let sum = 0;
    let count = 0;
    for (const near of neighbours.get(id) ?? []) {
      const position = at.get(near);
      if (position === undefined) continue;
      sum += position;
      count++;
    }
    return { id, index, key: count ? sum / count : index };
  });
  keyed.sort((a, b) => a.key - b.key || a.index - b.index);
  return keyed.map((entry) => entry.id);
}
