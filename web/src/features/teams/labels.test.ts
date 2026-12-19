import { DOT } from './labels';
import { describe, expect, it } from 'vitest';
import { chipText, roleLabel } from './labels';
import type { TeamCard } from './queries';

describe('roleLabel', () => {
  it('names what a member run does', () => {
    expect(roleLabel({ role: 'orchestrator', slot: 0, step: 'split' })).toBe('Orchestrating');
    expect(roleLabel({ role: 'orchestrator', slot: 0, step: 'merge' })).toBe('Resolving');
    expect(roleLabel({ role: 'builder', slot: 1, part: 0, step: 'build' })).toBe('Building 1');
    expect(roleLabel({ role: 'builder', slot: 0, part: 1, step: 'fix' })).toBe('Fixing 2');
    expect(roleLabel({ role: 'builder', slot: 2, step: 'build' })).toBe('Building 3');
    expect(roleLabel({ role: 'reviewer', slot: 1, step: 'review', focus: 'security' })).toBe(
      'Reviewing (security)',
    );
    expect(roleLabel({ role: 'reviewer', slot: 0, step: 'review' })).toBe('Reviewing');
  });
});

describe('chipText', () => {
  const card = (over: Partial<TeamCard>): TeamCard => ({
    ticketKey: 'ARC-0001',
    state: 'building',
    round: 1,
    maxRounds: 3,
    partsTotal: 3,
    partsBuilt: 2,
    ...over,
  });

  it('shows the state, the built parts while building and the round', () => {
    expect(chipText(card({}))).toBe(`Team${DOT}building 2/3${DOT}R1/3`);
    expect(chipText(card({ state: 'reviewing' }))).toBe(`Team${DOT}reviewing${DOT}R1/3`);
    expect(chipText(card({ state: 'held', round: 2 }))).toBe(`Team${DOT}held${DOT}R2/3`);
  });
});
