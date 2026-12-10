import { describe, expect, it } from 'vitest';
import { FORCE_STEPS, forceLayout, layoutSignature } from './forceLayout';
import { GAP_X, GAP_Y, NODE_HEIGHT, NODE_WIDTH, straightArrow, straightPath } from './layout';
import type { GraphLayout, LayoutEdge } from './layout';

function ids(count: number): string[] {
  return Array.from({ length: count }, (_, index) => `N${String(index)}`);
}

// Pairs of boxes that share ground, a gap included.
function overlapping(layout: GraphLayout): number {
  const boxes = [...layout.nodes.values()];
  let count = 0;
  for (let i = 0; i < boxes.length; i++) {
    for (let j = i + 1; j < boxes.length; j++) {
      const a = boxes[i];
      const b = boxes[j];
      if (!a || !b) continue;
      if (
        Math.abs(a.x - b.x) < NODE_WIDTH + GAP_X - 1 &&
        Math.abs(a.y - b.y) < NODE_HEIGHT + GAP_Y - 1
      ) {
        count++;
      }
    }
  }
  return count;
}

function distance(layout: GraphLayout, from: string, to: string): number {
  const a = layout.nodes.get(from);
  const b = layout.nodes.get(to);
  if (!a || !b) throw new Error('no such node');
  return Math.hypot((a.x - b.x) / (NODE_WIDTH + GAP_X), (a.y - b.y) / (NODE_HEIGHT + GAP_Y));
}

function ring(count: number): LayoutEdge[] {
  const all = ids(count);
  return all.map((from, index) => ({ from, to: all[(index + 1) % count] ?? from }));
}

// The page must not hang: more than twice what a laptop needs, a layout cold from the first call.
const BUDGET_MS = 1000;

describe('forceLayout', () => {
  it('places nothing for no nodes and one node at the padding', () => {
    const none = forceLayout([], []);
    expect(none.nodes.size).toBe(0);
    expect([none.width, none.height]).toEqual([0, 0]);
    const one = forceLayout(['A'], []);
    expect(one.nodes.get('A')).toMatchObject({ x: 16, y: 16 });
    expect(one.width).toBe(2 * 16 + NODE_WIDTH);
    expect(one.height).toBe(2 * 16 + NODE_HEIGHT);
  });

  it('gives the same picture for the same input', () => {
    const edges = ring(30);
    const first = forceLayout(ids(30), edges);
    const second = forceLayout(ids(30), edges);
    expect([...second.nodes]).toEqual([...first.nodes]);
  });

  it('draws straight edges', () => {
    expect(forceLayout(ids(3), ring(3)).routing).toBe('free');
  });

  it('takes a cycle in its stride and keeps linked nodes nearer than unlinked ones', () => {
    const layout = forceLayout(ids(12), ring(12));
    expect(layout.nodes.size).toBe(12);
    const linked = Array.from({ length: 12 }, (_, i) =>
      distance(layout, `N${String(i)}`, `N${String((i + 1) % 12)}`),
    );
    const across = Array.from({ length: 6 }, (_, i) =>
      distance(layout, `N${String(i)}`, `N${String(i + 6)}`),
    );
    expect(Math.max(...linked)).toBeLessThan(Math.min(...across));
  });

  it('pulls a clique together and keeps it apart from another one', () => {
    const left = ['A', 'B', 'C', 'D'];
    const right = ['W', 'X', 'Y', 'Z'];
    const clique = (group: string[]): LayoutEdge[] =>
      group.flatMap((from, i) => group.slice(i + 1).map((to) => ({ from, to })));
    const layout = forceLayout([...left, ...right], [...clique(left), ...clique(right)]);
    const within = Math.max(distance(layout, 'A', 'D'), distance(layout, 'W', 'Z'));
    expect(within).toBeLessThan(distance(layout, 'A', 'W'));
    expect(within).toBeLessThan(distance(layout, 'D', 'Z'));
  });

  it('packs nodes without an edge into a grid', () => {
    const layout = forceLayout(ids(40), []);
    // 40 nodes in five columns, not strewn over the plane
    expect(layout.width).toBeLessThan(6 * (NODE_WIDTH + GAP_X));
    expect(layout.height).toBeLessThan(9 * (NODE_HEIGHT + GAP_Y));
    const first = layout.nodes.get('N0');
    const second = layout.nodes.get('N1');
    expect(second?.x).toBe((first?.x ?? 0) + NODE_WIDTH + GAP_X);
    expect(second?.y).toBe(first?.y);
  });

  it('puts nodes without an edge below the ones with edges, as wide as those', () => {
    const linked = ['A', 'B', 'C', 'D', 'E', 'F'];
    const loners = ['x1', 'x2', 'x3', 'x4', 'x5', 'x6', 'x7', 'x8', 'x9', 'x10'];
    const edges = linked.slice(1).map((to, at) => ({ from: linked[at] ?? to, to }));
    const layout = forceLayout([...loners, ...linked], edges);
    const lowestLinked = Math.max(...linked.map((id) => layout.nodes.get(id)?.y ?? 0));
    for (const id of loners) {
      expect(layout.nodes.get(id)?.y ?? 0).toBeGreaterThan(lowestLinked + NODE_HEIGHT);
    }
    // the grid follows the sorted ids
    const order = loners
      .map((id) => layout.nodes.get(id))
      .sort((a, b) => (a?.y ?? 0) - (b?.y ?? 0));
    expect(order[0]?.y).toBe(layout.nodes.get('x1')?.y);
    expect(overlapping(layout)).toBe(0);
    const widthOfLinked =
      Math.max(...linked.map((id) => layout.nodes.get(id)?.x ?? 0)) -
      Math.min(...linked.map((id) => layout.nodes.get(id)?.x ?? 0));
    const widthOfLoners =
      Math.max(...loners.map((id) => layout.nodes.get(id)?.x ?? 0)) -
      Math.min(...loners.map((id) => layout.nodes.get(id)?.x ?? 0));
    expect(widthOfLoners).toBeLessThanOrEqual(widthOfLinked + NODE_WIDTH + GAP_X);
  });

  it('never lets two boxes overlap, however crowded', () => {
    expect(overlapping(forceLayout(ids(60), ring(60)))).toBe(0);
    const star = ids(80)
      .slice(1)
      .map((to) => ({ from: 'N0', to }));
    expect(overlapping(forceLayout(ids(80), star))).toBe(0);
    expect(overlapping(forceLayout(ids(200), []))).toBe(0);
  });

  it('lays out the most nodes a memory graph holds', () => {
    const all = ids(500);
    const edges = all.flatMap((from, index) => [
      { from, to: all[(index * 7 + 1) % 500] ?? from },
      { from, to: all[(index * 13 + 5) % 500] ?? from },
    ]);
    const layout = forceLayout(all, edges);
    expect(layout.nodes.size).toBe(500);
    expect(overlapping(layout)).toBe(0);
    for (const box of layout.nodes.values()) {
      expect(box.x).toBeGreaterThanOrEqual(16);
      expect(box.y).toBeGreaterThanOrEqual(16);
      expect(box.x + NODE_WIDTH).toBeLessThanOrEqual(layout.width - 16 + 0.001);
      expect(box.y + NODE_HEIGHT).toBeLessThanOrEqual(layout.height - 16 + 0.001);
    }
  });

  it('does not move a box when the ids come in another order', () => {
    const all = ids(40);
    const edges = [...ring(40), ...all.slice(0, 10).map((to) => ({ from: 'N20', to }))];
    const first = forceLayout(all, edges);
    const shuffled = all.map((_, at) => all[(at * 17 + 3) % 40] ?? '');
    const second = forceLayout(shuffled, [...edges].reverse());
    expect(new Set(shuffled).size).toBe(40);
    for (const id of all) {
      expect(second.nodes.get(id)).toEqual(first.nodes.get(id));
    }
  });

  it('lays out 500 nodes within a time budget', () => {
    const all = ids(500);
    const edges = all.flatMap((from, index) => [
      { from, to: all[(index * 7 + 1) % 500] ?? from },
      { from, to: all[(index * 13 + 5) % 500] ?? from },
    ]);
    const star = all.slice(1).map((to) => ({ from: 'N0', to }));
    for (const graph of [edges, star]) {
      const started = performance.now();
      forceLayout(all, graph);
      expect(performance.now() - started).toBeLessThan(BUDGET_MS);
    }
  });

  it('skips edges to nodes it does not hold, to themselves and repeated ones', () => {
    const plain = forceLayout(ids(4), [{ from: 'N0', to: 'N1' }]);
    const noisy = forceLayout(ids(4), [
      { from: 'N0', to: 'N1' },
      { from: 'N1', to: 'N0' },
      { from: 'N0', to: 'N1' },
      { from: 'N2', to: 'N2' },
      { from: 'N3', to: 'gone' },
      { from: 'gone', to: 'N3' },
    ]);
    expect([...noisy.nodes]).toEqual([...plain.nodes]);
  });

  it('runs a fixed number of steps', () => {
    expect(FORCE_STEPS).toBe(120);
  });
});

describe('layoutSignature', () => {
  it('is the same for any order and direction, and differs for another graph', () => {
    const edges: LayoutEdge[] = [
      { from: 'A', to: 'B' },
      { from: 'B', to: 'C' },
    ];
    const same = layoutSignature(
      ['C', 'A', 'B'],
      [
        { from: 'C', to: 'B' },
        { from: 'B', to: 'A' },
        { from: 'A', to: 'A' },
        { from: 'A', to: 'gone' },
      ],
    );
    expect(same).toBe(layoutSignature(['A', 'B', 'C'], edges));
    expect(layoutSignature(['A', 'B', 'C'], [{ from: 'A', to: 'B' }])).not.toBe(same);
    expect(layoutSignature(['A', 'B', 'C', 'D'], edges)).not.toBe(same);
  });
});

describe('straight edges', () => {
  const box = (x: number, y: number) => ({ x, y, layer: 0, order: 0 });

  it('runs between the borders of two boxes', () => {
    expect(straightPath(box(0, 0), box(400, 0))).toBe('M 230 32 L 400 32');
    expect(straightPath(box(0, 0), box(0, 200))).toBe('M 115 64 L 115 200');
  });

  it('leaves a box by the side the line crosses', () => {
    // a steep line leaves through the bottom, a flat one through the right side
    expect(straightPath(box(0, 0), box(100, 400))).toMatch(/^M [\d.]+ 64 L [\d.]+ 400$/);
    expect(straightPath(box(0, 0), box(600, 100))).toMatch(/^M 230 [\d.]+ L 600 [\d.]+$/);
  });

  it('puts the arrow head on the border of the target, pointing along the line', () => {
    expect(straightArrow(box(0, 0), box(400, 0))).toBe('M 400 32 L 392 36 L 392 28 Z');
    expect(straightArrow(box(0, 0), box(0, 200))).toBe('M 115 200 L 111 192 L 119 192 Z');
  });

  it('draws nothing for two boxes on one spot', () => {
    expect(straightArrow(box(10, 10), box(10, 10))).toBe('');
  });
});
