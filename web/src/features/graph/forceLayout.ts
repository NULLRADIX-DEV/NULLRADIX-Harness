import {
  GAP_X,
  GAP_Y,
  NODE_HEIGHT,
  NODE_WIDTH,
  PADDING,
  type GraphLayout,
  type LayoutEdge,
  type NodeBox,
} from './layout';

// Force layout for graphs with cycles: the same input gives the same picture, in a fixed number of
// steps. Nodes start on a spiral by index, so nothing is random.

// Steps of the spring model; the cost is this many times the pairs of nodes.
export const FORCE_STEPS = 120;
// Rounds that push overlapping boxes apart once the springs are done.
const SEPARATION_ROUNDS = 1000;
// A box and its gap make one cell; the model measures in cells, so a step is the same in both axes.
const CELL_X = NODE_WIDTH + GAP_X;
const CELL_Y = NODE_HEIGHT + GAP_Y;
// Wanted length of an edge in cells.
const SPRING = 1.8;
// Nodes farther apart than this do not repel; unlinked parts then pack round the middle.
const REPEL_RANGE = 3 * SPRING;
// Pull towards the middle in 1/cells; it keeps unlinked parts of the graph together.
const GRAVITY = 0.04;
const FIRST_MOVE = 1;
const LAST_MOVE = 0.02;
// Nodes on one spot are moved apart by this much per index.
const NUDGE = 0.01;
// Angle between two nodes of the spiral.
const GOLDEN_ANGLE = 2.399963229728653;

// Empty rows between the nodes with edges and the grid of those without.
const SHELF_GAP = 1.5;

interface Point {
  x: number;
  y: number;
}

const ORIGIN: Point = { x: 0, y: 0 };

function spiral(count: number): Point[] {
  return Array.from({ length: count }, (_, index) => {
    const radius = SPRING * Math.sqrt(index + 0.5);
    const angle = index * GOLDEN_ANGLE;
    return { x: radius * Math.cos(angle), y: radius * Math.sin(angle) };
  });
}

// Springs along the edges, repulsion between all nodes, gravity to the middle, a cooling step size.
function relax(points: Point[], links: readonly (readonly [number, number])[]): void {
  const count = points.length;
  const moveX = new Float64Array(count);
  const moveY = new Float64Array(count);
  for (let step = 0; step < FORCE_STEPS; step++) {
    const cap = FIRST_MOVE + (LAST_MOVE - FIRST_MOVE) * (step / (FORCE_STEPS - 1));
    moveX.fill(0);
    moveY.fill(0);
    for (let i = 0; i < count; i++) {
      const a = points[i];
      if (!a) continue;
      for (let j = i + 1; j < count; j++) {
        const b = points[j];
        if (!b) continue;
        let dx = a.x - b.x;
        let dy = a.y - b.y;
        let squared = dx * dx + dy * dy;
        if (squared < NUDGE * NUDGE) {
          dx = (i - j) * NUDGE;
          dy = 0;
          squared = dx * dx;
        }
        if (squared > REPEL_RANGE * REPEL_RANGE) continue;
        // repulsion k^2 / d along the line, written for the difference vector
        const push = (SPRING * SPRING) / squared;
        moveX[i] = (moveX[i] ?? 0) + dx * push;
        moveY[i] = (moveY[i] ?? 0) + dy * push;
        moveX[j] = (moveX[j] ?? 0) - dx * push;
        moveY[j] = (moveY[j] ?? 0) - dy * push;
      }
    }
    for (const [from, to] of links) {
      const a = points[from];
      const b = points[to];
      if (!a || !b) continue;
      const dx = a.x - b.x;
      const dy = a.y - b.y;
      // attraction d^2 / k along the line, written for the difference vector
      const pull = Math.hypot(dx, dy) / SPRING;
      moveX[from] = (moveX[from] ?? 0) - dx * pull;
      moveY[from] = (moveY[from] ?? 0) - dy * pull;
      moveX[to] = (moveX[to] ?? 0) + dx * pull;
      moveY[to] = (moveY[to] ?? 0) + dy * pull;
    }
    for (let i = 0; i < count; i++) {
      const point = points[i];
      if (!point) continue;
      const x = (moveX[i] ?? 0) - point.x * GRAVITY;
      const y = (moveY[i] ?? 0) - point.y * GRAVITY;
      const length = Math.hypot(x, y);
      if (length === 0) continue;
      const scale = Math.min(length, cap) / length;
      point.x += x * scale;
      point.y += y * scale;
    }
  }
}

// Moves every overlapping pair apart along the axis they overlap least, until none overlaps.
function separate(points: Point[]): void {
  for (let round = 0; round < SEPARATION_ROUNDS; round++) {
    let moved = false;
    for (let i = 0; i < points.length; i++) {
      const a = points[i];
      if (!a) continue;
      for (let j = i + 1; j < points.length; j++) {
        const b = points[j];
        if (!b) continue;
        const dx = a.x - b.x;
        const dy = a.y - b.y;
        const overlapX = 1 - Math.abs(dx);
        const overlapY = 1 - Math.abs(dy);
        if (overlapX <= 0 || overlapY <= 0) continue;
        moved = true;
        // a tiny extra keeps a pair that touches exactly from counting as overlapping again
        if (overlapX <= overlapY) {
          const half = overlapX / 2 + NUDGE / 2;
          const sign = dx === 0 ? (i < j ? 1 : -1) : Math.sign(dx);
          a.x += sign * half;
          b.x -= sign * half;
        } else {
          const half = overlapY / 2 + NUDGE / 2;
          const sign = dy === 0 ? (i < j ? 1 : -1) : Math.sign(dy);
          a.y += sign * half;
          b.y -= sign * half;
        }
      }
    }
    if (!moved) return;
  }
}

// Places the nodes with edges by springs along them; edges with an unknown end or to themselves are
// skipped, and nodes left without an edge go to a grid below. The result has no overlapping boxes
// and straight edge routing.
export function forceLayout(ids: readonly string[], edges: readonly LayoutEdge[]): GraphLayout {
  const index = new Map(ids.map((id, at) => [id, at]));
  const seen = new Set<number>();
  const links: [number, number][] = [];
  for (const edge of edges) {
    const from = index.get(edge.from);
    const to = index.get(edge.to);
    if (from === undefined || to === undefined || from === to) continue;
    // a pair joined in both directions pulls once
    const pair = Math.min(from, to) * ids.length + Math.max(from, to);
    if (seen.has(pair)) continue;
    seen.add(pair);
    links.push([from, to]);
  }
  // nodes without an edge have nothing to be placed by: they wait in a grid below the rest
  const joined = [...new Set(links.flat())].sort((a, b) => a - b);
  const slot = new Map(joined.map((at, position) => [at, position]));
  const points = spiral(joined.length);
  relax(
    points,
    links.map(([from, to]) => [slot.get(from) ?? 0, slot.get(to) ?? 0]),
  );
  separate(points);
  const alone = ids.map((_, at) => at).filter((at) => !slot.has(at));
  const placed = new Map<number, Point>(
    joined.map((at, position) => [at, points[position] ?? ORIGIN]),
  );
  const columns = shelfColumns(alone.length, points);
  const shelfTop = points.length ? Math.max(...points.map((point) => point.y)) + SHELF_GAP : 0;
  const shelfLeft = points.length ? Math.min(...points.map((point) => point.x)) : 0;
  alone.forEach((at, position) => {
    placed.set(at, {
      x: shelfLeft + (position % columns),
      y: shelfTop + Math.floor(position / columns),
    });
  });
  const all = [...placed.values()];
  const left = Math.min(...all.map((point) => point.x));
  const top = Math.min(...all.map((point) => point.y));
  const right = Math.max(...all.map((point) => point.x));
  const bottom = Math.max(...all.map((point) => point.y));
  const nodes = new Map<string, NodeBox>();
  ids.forEach((id, order) => {
    const point = placed.get(order);
    if (!point) return;
    nodes.set(id, {
      x: PADDING + (point.x - left) * CELL_X,
      y: PADDING + (point.y - top) * CELL_Y,
      layer: 0,
      order,
    });
  });
  return {
    nodes,
    width: ids.length ? 2 * PADDING + (right - left) * CELL_X + NODE_WIDTH : 0,
    height: ids.length ? 2 * PADDING + (bottom - top) * CELL_Y + NODE_HEIGHT : 0,
    routing: 'free',
  };
}

// As wide as the nodes with edges; without any, a wide block as a screen is.
function shelfColumns(count: number, joined: readonly Point[]): number {
  if (count === 0) return 1;
  if (joined.length === 0) return Math.ceil(Math.sqrt(count / 2));
  const xs = joined.map((point) => point.x);
  const cells = Math.ceil(Math.max(...xs) - Math.min(...xs)) + 1;
  return Math.max(1, Math.min(count, cells));
}
