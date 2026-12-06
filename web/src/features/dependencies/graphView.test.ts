import { describe, expect, it } from 'vitest';
import { criticalPairs, dependentsOf, findNode } from './graphView';

describe('the critical path', () => {
  it('is read as pairs from dependency to dependent', () => {
    expect([...criticalPairs(['A', 'B', 'C'])]).toEqual(['A>B', 'B>C']);
    expect(criticalPairs(['A']).size).toBe(0);
    expect(criticalPairs([]).size).toBe(0);
  });
});

describe('dependents', () => {
  const edges = [
    { from: 'A', to: 'B' },
    { from: 'B', to: 'C' },
    { from: 'A', to: 'D' },
    { from: 'C', to: 'A' },
  ];

  it('are all walked and a cycle ends the walk', () => {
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
