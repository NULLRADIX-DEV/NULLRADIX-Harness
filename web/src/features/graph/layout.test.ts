import { describe, expect, it } from 'vitest';
import {
  GAP_X,
  NODE_HEIGHT,
  NODE_WIDTH,
  PADDING,
  arrowPath,
  edgePath,
  layoutGraph,
  type GraphLayout,
  type LayoutEdge,
} from './layout';

// Crossings between edges of neighbouring layers, to check the order.
function crossings(layout: GraphLayout, edges: readonly LayoutEdge[]): number {
  const adjacent = edges.flatMap((edge) => {
    const a = layout.nodes.get(edge.from);
    const b = layout.nodes.get(edge.to);
    return a && b?.layer === a.layer + 1 ? [{ a, b }] : [];
  });
  let total = 0;
  adjacent.forEach((p, at) => {
    for (const q of adjacent.slice(at + 1)) {
      if (p.a.layer !== q.a.layer) continue;
      if ((p.a.order - q.a.order) * (p.b.order - q.b.order) < 0) total++;
    }
  });
  return total;
}

function box(layout: GraphLayout, id: string) {
  const found = layout.nodes.get(id);
  if (!found) throw new Error(`no box for ${id}`);
  return found;
}

function overlapping(layout: GraphLayout): number {
  const seen = new Set<string>();
  for (const { x, y } of layout.nodes.values()) seen.add(`${String(x)}:${String(y)}`);
  return layout.nodes.size - seen.size;
}

const keys = (count: number) =>
  Array.from({ length: count }, (_, index) => `ARC-${String(index + 1).padStart(4, '0')}`);

describe('layoutGraph', () => {
  it('puts dependencies left of their dependents on the longest path', () => {
    const layout = layoutGraph(
      ['A', 'B', 'C', 'D'],
      [
        { from: 'A', to: 'B' },
        { from: 'B', to: 'C' },
        { from: 'A', to: 'C' },
        { from: 'D', to: 'C' },
      ],
    );
    expect([box(layout, 'A').layer, box(layout, 'B').layer, box(layout, 'C').layer]).toEqual([
      0, 1, 2,
    ]);
    expect(box(layout, 'D').layer).toBe(0);
    expect(box(layout, 'C').x).toBe(PADDING + 2 * (NODE_WIDTH + GAP_X));
    expect(layout.width).toBe(2 * PADDING + 3 * NODE_WIDTH + 2 * GAP_X);
  });

  it('skips edges with an unknown end and edges to themselves', () => {
    const layout = layoutGraph(
      ['A', 'B'],
      [
        { from: 'A', to: 'Z' },
        { from: 'B', to: 'B' },
      ],
    );
    expect(box(layout, 'A').layer).toBe(0);
    expect(box(layout, 'B').layer).toBe(0);
    expect(layout.nodes.has('Z')).toBe(false);
  });

  it('orders a layer by its neighbours to remove crossings', () => {
    const edges = [
      { from: 'A', to: 'D' },
      { from: 'B', to: 'C' },
    ];
    const layout = layoutGraph(['A', 'B', 'C', 'D'], edges);
    expect(crossings(layout, edges)).toBe(0);
    expect(box(layout, 'D').order).toBe(0);
  });

  it('keeps nodes without neighbours where they were given', () => {
    const layout = layoutGraph(['C', 'A', 'B'], []);
    expect([...layout.nodes.keys()]).toEqual(['C', 'A', 'B']);
    expect(box(layout, 'C').order).toBe(0);
    expect(layout.height).toBe(2 * PADDING + 3 * NODE_HEIGHT + 2 * 26);
  });

  it('lays out an empty graph with no size', () => {
    expect(layoutGraph([], [])).toEqual({
      nodes: new Map(),
      width: 0,
      height: 0,
      routing: 'layered',
    });
  });

  it('lays out a chain and a wide layer of 2000 tickets without overlap', () => {
    const chain = keys(2000);
    const chained = layoutGraph(
      chain,
      chain.slice(1).map((to, index) => ({ from: chain[index] ?? '', to })),
    );
    expect(box(chained, 'ARC-2000').layer).toBe(1999);
    expect(overlapping(chained)).toBe(0);

    const wide = layoutGraph(
      ['ROOT', ...chain],
      chain.map((to) => ({ from: 'ROOT', to })),
    );
    expect(box(wide, 'ARC-2000').layer).toBe(1);
    expect(overlapping(wide)).toBe(0);
    expect(wide.nodes.size).toBe(2001);
  });
});

describe('edgePath', () => {
  it('runs from the right edge of the dependency to the left edge of the dependent', () => {
    const from = { x: 0, y: 0, layer: 0, order: 0 };
    const to = { x: 300, y: 100, layer: 1, order: 0 };
    const path = edgePath(from, to);
    expect(path.startsWith(`M ${String(NODE_WIDTH)} ${String(NODE_HEIGHT / 2)}`)).toBe(true);
    expect(path.endsWith(`300 ${String(100 + NODE_HEIGHT / 2)}`)).toBe(true);
    expect(arrowPath(to)).toBe('M 300 132 L 292 128 L 292 136 Z');
  });
});
