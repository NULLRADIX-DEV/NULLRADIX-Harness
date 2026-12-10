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

// Force layout for graphs with cycles: fixed steps from a spiral, so one input gives one picture.

// Steps of the spring model; each costs the nodes near each other, found by a grid.
export const FORCE_STEPS = 120;
// Rounds that push overlapping boxes apart once the springs are done; each costs the near pairs.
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

// The points sorted into columns of square cells of one size, so near points are found by place.
interface Grid {
  // coordinates in cell order, and the point each place holds
  x: Float64Array;
  y: Float64Array;
  who: Int32Array;
  // the cell of each point, and the first place of each cell
  cells: Int32Array;
  start: Int32Array;
  cursor: Int32Array;
  rows: number;
  total: number;
}

function newGrid(count: number): Grid {
  return {
    x: new Float64Array(count),
    y: new Float64Array(count),
    who: new Int32Array(count),
    cells: new Int32Array(count),
    start: new Int32Array(1),
    cursor: new Int32Array(1),
    rows: 1,
    total: 1,
  };
}

// Sorts `points` into cells `range` wide; the buffers of the grid are reused.
function fillGrid(grid: Grid, points: readonly Point[], range: number): void {
  let minX = Infinity;
  let minY = Infinity;
  let maxX = -Infinity;
  let maxY = -Infinity;
  for (const { x, y } of points) {
    minX = Math.min(minX, x);
    minY = Math.min(minY, y);
    maxX = Math.max(maxX, x);
    maxY = Math.max(maxY, y);
  }
  grid.rows = Math.floor((maxY - minY) / range) + 1;
  grid.total = grid.rows * (Math.floor((maxX - minX) / range) + 1);
  if (grid.start.length < grid.total + 1) {
    grid.start = new Int32Array(grid.total + 1);
    grid.cursor = new Int32Array(grid.total + 1);
  }
  const { start, cursor, cells, who, x, y, rows, total } = grid;
  start.fill(0, 0, total + 1);
  points.forEach((point, at) => {
    const cell = Math.floor((point.x - minX) / range) * rows + Math.floor((point.y - minY) / range);
    cells[at] = cell;
    start[cell + 1] = (start[cell + 1] ?? 0) + 1;
  });
  for (let cell = 1; cell <= total; cell++) {
    start[cell] = (start[cell] ?? 0) + (start[cell - 1] ?? 0);
  }
  cursor.set(start.subarray(0, total));
  points.forEach((point, at) => {
    const cell = cells[at] ?? 0;
    const place = cursor[cell] ?? 0;
    cursor[cell] = place + 1;
    who[place] = at;
    x[place] = point.x;
    y[place] = point.y;
  });
}

// Two runs of places to meet, so each near pair is met once: after it, then the cells to its right.
function runsOf(grid: Grid, place: number, runs: Int32Array): void {
  const { start, rows, total } = grid;
  const cell = grid.cells[grid.who[place] ?? 0] ?? 0;
  const row = cell % rows;
  const below = row + 1 < rows ? 2 : 1;
  const beside = cell + rows;
  runs[0] = place + 1;
  runs[1] = start[cell + below] ?? 0;
  runs[2] = beside < total ? (start[beside - (row > 0 ? 1 : 0)] ?? 0) : 0;
  runs[3] = beside < total ? (start[beside + below] ?? 0) : 0;
}

// Springs along edges, repulsion between near nodes, gravity to the middle, a cooling step.
function relax(points: Point[], links: readonly (readonly [number, number])[]): void {
  const count = points.length;
  if (count === 0) return;
  const moveX = new Float64Array(count);
  const moveY = new Float64Array(count);
  const grid = newGrid(count);
  const runs = new Int32Array(4);
  for (let step = 0; step < FORCE_STEPS; step++) {
    const cap = FIRST_MOVE + (LAST_MOVE - FIRST_MOVE) * (step / (FORCE_STEPS - 1));
    moveX.fill(0);
    moveY.fill(0);
    fillGrid(grid, points, REPEL_RANGE);
    const { x, y, who } = grid;
    for (let a = 0; a < count; a++) {
      runsOf(grid, a, runs);
      const ax = x[a] ?? 0;
      const ay = y[a] ?? 0;
      const i = who[a] ?? 0;
      for (let run = 0; run < 4; run += 2) {
        for (let b = runs[run] ?? 0; b < (runs[run + 1] ?? 0); b++) {
          let dx = ax - (x[b] ?? 0);
          let dy = ay - (y[b] ?? 0);
          if (Math.abs(dx) >= REPEL_RANGE || Math.abs(dy) >= REPEL_RANGE) continue;
          const j = who[b] ?? 0;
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
  const count = points.length;
  if (count === 0) return;
  const grid = newGrid(count);
  const runs = new Int32Array(4);
  for (let round = 0; round < SEPARATION_ROUNDS; round++) {
    // a box is one cell wide; pairs that start to overlap during the round are met in the next
    fillGrid(grid, points, 1);
    const { x, y, who } = grid;
    let moved = false;
    for (let a = 0; a < count; a++) {
      runsOf(grid, a, runs);
      for (let run = 0; run < 4; run += 2) {
        for (let b = runs[run] ?? 0; b < (runs[run + 1] ?? 0); b++) {
          const dx = (x[a] ?? 0) - (x[b] ?? 0);
          const dy = (y[a] ?? 0) - (y[b] ?? 0);
          const overlapX = 1 - Math.abs(dx);
          const overlapY = 1 - Math.abs(dy);
          if (overlapX <= 0 || overlapY <= 0) continue;
          moved = true;
          // a tiny extra keeps a pair that touches exactly from counting as overlapping again
          if (overlapX <= overlapY) {
            const half = overlapX / 2 + NUDGE / 2;
            const sign = dx === 0 ? 1 : Math.sign(dx);
            x[a] = (x[a] ?? 0) + sign * half;
            x[b] = (x[b] ?? 0) - sign * half;
          } else {
            const half = overlapY / 2 + NUDGE / 2;
            const sign = dy === 0 ? 1 : Math.sign(dy);
            y[a] = (y[a] ?? 0) + sign * half;
            y[b] = (y[b] ?? 0) - sign * half;
          }
        }
      }
    }
    if (!moved) return;
    for (let place = 0; place < count; place++) {
      const point = points[who[place] ?? 0];
      if (!point) continue;
      point.x = x[place] ?? 0;
      point.y = y[place] ?? 0;
    }
  }
}

// The nodes and the pairs they are joined by, whatever the order or direction of the input.
export function layoutSignature(ids: readonly string[], edges: readonly LayoutEdge[]): string {
  const known = new Set(ids);
  const pairs = new Set<string>();
  for (const { from, to } of edges) {
    if (from === to || !known.has(from) || !known.has(to)) continue;
    pairs.add(JSON.stringify(from < to ? [from, to] : [to, from]));
  }
  return JSON.stringify([[...known].sort(), [...pairs].sort()]);
}

// Springs place the nodes with edges, a grid the rest; the sorted ids, not the input, fix it.
export function forceLayout(input: readonly string[], edges: readonly LayoutEdge[]): GraphLayout {
  const ids = [...input].sort();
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
    links.push([Math.min(from, to), Math.max(from, to)]);
  }
  // the order of the edges in the input does not change the sums
  links.sort((a, b) => a[0] - b[0] || a[1] - b[1]);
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
