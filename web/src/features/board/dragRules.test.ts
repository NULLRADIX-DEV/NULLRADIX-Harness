import { describe, expect, it } from 'vitest';
import { allowedTargets, canDrop, stepTarget, statusOf } from './dragRules';

const free = { column: 'backlog', dependsOpen: [], openQuestions: [] } as const;

describe('drag rules', () => {
  it('takes every column but its own and Waiting', () => {
    expect(allowedTargets(free)).toEqual([
      'in-planning',
      'planned',
      'in-progress',
      'blocked',
      'done',
      'not-needed',
    ]);
    expect(statusOf('waiting')).toBeNull();
    expect(statusOf('planned')).toBe('planned');
  });

  it('keeps a ticket with open dependencies or questions out of In progress and Done', () => {
    for (const held of [{ dependsOpen: ['ARC-0002'] }, { openQuestions: ['ARC-Q0001'] }]) {
      const card = { ...free, column: 'waiting', ...held } as const;
      expect(canDrop(card, 'in-progress')).toBe(false);
      expect(canDrop(card, 'done')).toBe(false);
      expect(canDrop(card, 'planned')).toBe(true);
      expect(canDrop(card, 'blocked')).toBe(true);
    }
  });

  it('steps to the next allowed column and stops at the edges', () => {
    expect(stepTarget(free, 1)).toBe('planned');
    expect(stepTarget(free, -1)).toBeNull();
    const held = { ...free, column: 'planned', dependsOpen: ['ARC-0002'] } as const;
    expect(stepTarget(held, 1)).toBe('blocked');
    expect(stepTarget({ ...free, column: 'not-needed' }, 1)).toBeNull();
    expect(stepTarget({ ...free, column: 'in-planning' }, -1)).toBe('backlog');
  });

  it('never steps into In planning or In progress, which start a run', () => {
    expect(stepTarget({ ...free, column: 'backlog' }, 1)).toBe('planned');
    expect(stepTarget({ ...free, column: 'planned' }, 1)).toBe('blocked');
    expect(stepTarget({ ...free, column: 'planned' }, -1)).toBe('backlog');
    expect(stepTarget({ ...free, column: 'blocked' }, -1)).toBe('planned');
    expect(stepTarget({ ...free, column: 'in-progress' }, 1)).toBe('blocked');
    expect(stepTarget({ ...free, column: 'in-planning' }, 1)).toBe('planned');
  });

  it('still allows a drop on a run column by pointer', () => {
    expect(canDrop(free, 'in-planning')).toBe(true);
    expect(canDrop({ ...free, column: 'planned' }, 'in-progress')).toBe(true);
  });
});
