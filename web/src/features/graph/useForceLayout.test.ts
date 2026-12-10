import { renderHook } from '@testing-library/react';
import { describe, expect, it } from 'vitest';
import { useForceLayout } from './useForceLayout';
import type { LayoutEdge } from './layout';

const EDGES: LayoutEdge[] = [
  { from: 'A', to: 'B' },
  { from: 'B', to: 'C' },
];

describe('useForceLayout', () => {
  it('keeps the layout while the nodes and pairs stay the same', () => {
    const { result, rerender } = renderHook(({ ids, edges }) => useForceLayout(ids, edges), {
      initialProps: { ids: ['A', 'B', 'C'], edges: EDGES },
    });
    const first = result.current;

    rerender({ ids: ['C', 'B', 'A'], edges: [...EDGES].reverse() });

    expect(result.current).toBe(first);
  });

  it('lays out again when a node or a pair changes', () => {
    const { result, rerender } = renderHook(({ ids, edges }) => useForceLayout(ids, edges), {
      initialProps: { ids: ['A', 'B', 'C'], edges: EDGES },
    });
    const first = result.current;

    rerender({ ids: ['A', 'B', 'C', 'D'], edges: EDGES });
    const second = result.current;
    expect(second).not.toBe(first);
    expect(second.nodes.size).toBe(4);

    rerender({ ids: ['A', 'B', 'C', 'D'], edges: [...EDGES, { from: 'C', to: 'D' }] });
    expect(result.current).not.toBe(second);
  });
});
