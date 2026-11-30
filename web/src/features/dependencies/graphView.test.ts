import { describe, expect, it } from 'vitest';
import { layoutGraph } from './graphLayout';
import {
  MAX_SCALE,
  covers,
  criticalPairs,
  cullRect,
  dependentsOf,
  edgeGroups,
  edgeRole,
  findNode,
  fitView,
  neighboursOf,
  nodesIn,
  zoomAt,
  type DrawnEdge,
} from './graphView';

const STAGE = { w: 1000, h: 600 };

describe('the view', () => {
  it('fits a large graph and never zooms a small one past 100 %', () => {
    const large = fitView({ w: 4000, h: 1000 }, STAGE);
    expect(large.scale).toBeCloseTo((1000 - 48) / 4000);
    expect(large.x).toBeCloseTo((1000 - 4000 * large.scale) / 2);
    expect(fitView({ w: 100, h: 100 }, STAGE)).toEqual({ x: 450, y: 250, scale: 1 });
    expect(fitView({ w: 100, h: 100 }, { w: 0, h: 0 })).toEqual({ x: 0, y: 0, scale: 1 });
  });

  it('zooms around a point between the fit scale and the maximum', () => {
    const view = { x: 0, y: 0, scale: 1 };
    const zoomed = zoomAt(view, 2, { x: 100, y: 50 }, 0.2);
    expect(zoomed).toEqual({ x: -100, y: -50, scale: 2 });
    expect(zoomAt(zoomed, 10, { x: 0, y: 0 }, 0.2).scale).toBe(MAX_SCALE);
    expect(zoomAt(view, 0.01, { x: 0, y: 0 }, 0.2).scale).toBe(0.2);
  });

  it('draws a quarter screen around the visible part and redraws once the screen leaves it', () => {
    const view = { x: -500, y: 0, scale: 1 };
    const rect = cullRect(view, STAGE);
    expect(rect).toEqual({ left: 250, top: -150, right: 1750, bottom: 750 });
    expect(covers(rect, { ...view, x: -700 }, STAGE)).toBe(true);
    expect(covers(rect, { ...view, x: -800 }, STAGE)).toBe(false);
    expect(covers(rect, { ...view, scale: 0.5 }, STAGE)).toBe(false);
  });

  it('keeps only the nodes near the screen', () => {
    const ids = Array.from({ length: 100 }, (_, index) => `N${String(index)}`);
    const layout = layoutGraph(
      ids,
      ids.slice(1).map((to, index) => ({ from: ids[index] ?? '', to })),
    );
    const shown = nodesIn(layout, ids, cullRect({ x: 0, y: 0, scale: 1 }, STAGE));
    expect(shown[0]).toBe('N0');
    expect(shown.length).toBeLessThan(10);
  });
});

describe('edges', () => {
  const layout = layoutGraph(
    ['A', 'B', 'C', 'D'],
    [
      { from: 'A', to: 'B' },
      { from: 'B', to: 'C' },
      { from: 'A', to: 'D' },
    ],
  );
  const edges: DrawnEdge[] = [
    { from: 'A', to: 'B', kind: 'normal' },
    { from: 'B', to: 'C', kind: 'normal' },
    { from: 'A', to: 'D', kind: 'normal' },
    { from: 'C', to: 'A', kind: 'cycle' },
  ];
  const everything = { left: -1e9, top: -1e9, right: 1e9, bottom: 1e9 };

  it('merge into one path per look with highlighted ones last', () => {
    const plain = edgeGroups(edges, layout, everything, null, criticalPairs(['A', 'B', 'C']));
    expect(plain.map((group) => group.className)).toEqual([
      'dep-graph-edge is-critical',
      'dep-graph-edge',
      'dep-graph-edge is-cycle',
    ]);
    expect(plain[0]?.lines.split('M').length).toBe(3);
    const hovered = edgeGroups(edges, layout, everything, 'B', new Set());
    expect(hovered.map((group) => group.className)).toEqual([
      'dep-graph-edge is-dimmed',
      'dep-graph-edge is-cycle is-dimmed',
      'dep-graph-edge is-upstream',
      'dep-graph-edge is-downstream',
    ]);
  });

  it('leave out edges far from the screen', () => {
    const far = { left: 5000, top: 5000, right: 6000, bottom: 6000 };
    expect(edgeGroups(edges, layout, far, null, new Set())).toEqual([]);
  });

  it('tell dependencies from dependents of the node under the pointer', () => {
    expect(edgeRole({ from: 'A', to: 'B' }, 'B')).toBe('upstream');
    expect(edgeRole({ from: 'A', to: 'B' }, 'A')).toBe('downstream');
    expect(edgeRole({ from: 'A', to: 'B' }, 'C')).toBe('dimmed');
    expect(edgeRole({ from: 'A', to: 'B' }, null)).toBeNull();
    expect([...neighboursOf('B', edges)].sort()).toEqual(['A', 'C']);
  });

  it('walk all dependents and stop at a cycle', () => {
    expect([...dependentsOf('A', edges)].sort()).toEqual(['B', 'C', 'D']);
    expect([...dependentsOf('C', edges)].sort()).toEqual(['A', 'B', 'D']);
    expect(dependentsOf('D', edges).size).toBe(0);
  });
});

describe('findNode', () => {
  const nodes = [
    { key: 'ARC-0001', title: 'Login form' },
    { key: 'ARC-0010', title: 'Billing' },
  ];

  it('prefers an exact key, then a key by number, then a title', () => {
    expect(findNode(nodes, 'arc-0010')).toBe('ARC-0010');
    expect(findNode(nodes, 'arc-1')).toBe('ARC-0001');
    expect(findNode(nodes, '10')).toBe('ARC-0010');
    expect(findNode(nodes, 'bill')).toBe('ARC-0010');
    expect(findNode(nodes, 'nothing')).toBeNull();
    expect(findNode(nodes, ' ')).toBeNull();
    const ported = [
      { key: 'ARC-0001', title: 'Port 7 screens' },
      { key: 'ARC-0007', title: 'X' },
    ];
    expect(findNode(ported, '7')).toBe('ARC-0007');
  });
});
