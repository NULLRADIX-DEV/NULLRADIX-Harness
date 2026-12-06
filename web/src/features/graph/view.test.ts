import { describe, expect, it } from 'vitest';
import { layoutGraph } from './layout';
import {
  covers,
  cullRect,
  edgeGroups,
  edgeRole,
  neighboursOf,
  nodesIn,
  type DrawnEdge,
} from './view';

const STAGE = { w: 1000, h: 600 };

describe('the view', () => {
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
    { from: 'A', to: 'B', kind: 'normal', look: 'is-critical' },
    { from: 'B', to: 'C', kind: 'normal', look: 'is-critical' },
    { from: 'A', to: 'D', kind: 'normal' },
    { from: 'C', to: 'A', kind: 'cycle' },
  ];
  const everything = { left: -1e9, top: -1e9, right: 1e9, bottom: 1e9 };

  it('merge into one path per look with highlighted ones last', () => {
    const plain = edgeGroups(edges, layout, everything, null);
    expect(plain.map((group) => group.className)).toEqual([
      'graph-edge is-critical',
      'graph-edge',
      'graph-edge is-cycle',
    ]);
    expect(plain[0]?.lines.split('M').length).toBe(3);
    const hovered = edgeGroups(edges, layout, everything, 'B');
    expect(hovered.map((group) => group.className)).toEqual([
      'graph-edge is-dimmed',
      'graph-edge is-cycle is-dimmed',
      'graph-edge is-critical is-upstream',
      'graph-edge is-critical is-downstream',
    ]);
  });

  it('keep the order of looks apart from the highlighted ones', () => {
    const widths: DrawnEdge[] = [
      { from: 'A', to: 'B', kind: 'normal', look: 'is-w1' },
      { from: 'B', to: 'C', kind: 'normal', look: 'is-w4' },
      { from: 'A', to: 'D', kind: 'normal', look: 'is-w1' },
    ];
    const groups = edgeGroups(widths, layout, everything, null);
    expect(groups.map((group) => group.className)).toEqual([
      'graph-edge is-w1',
      'graph-edge is-w4',
    ]);
    expect(groups[0]?.lines.split('M').length).toBe(3);
  });

  it('leave out edges far from the screen', () => {
    const far = { left: 5000, top: 5000, right: 6000, bottom: 6000 };
    expect(edgeGroups(edges, layout, far, null)).toEqual([]);
  });

  it('tell dependencies from dependents of the node under the pointer', () => {
    expect(edgeRole({ from: 'A', to: 'B' }, 'B')).toBe('upstream');
    expect(edgeRole({ from: 'A', to: 'B' }, 'A')).toBe('downstream');
    expect(edgeRole({ from: 'A', to: 'B' }, 'C')).toBe('dimmed');
    expect(edgeRole({ from: 'A', to: 'B' }, null)).toBeNull();
    expect([...neighboursOf('B', edges)].sort()).toEqual(['A', 'C']);
  });
});
