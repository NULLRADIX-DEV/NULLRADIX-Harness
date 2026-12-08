import { describe, expect, it } from 'vitest';
import { allowedTargets, canDrop, groupStepTarget, stepTarget, statusOf } from './dragRules';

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

  it('steps a group past the run columns to the first column one of its cards takes', () => {
    const planned = { ...free, column: 'planned' } as const;
    expect(groupStepTarget([planned, planned], 1)).toBe('blocked');
    expect(groupStepTarget([planned, planned], -1)).toBe('backlog');
    expect(groupStepTarget([{ ...free, column: 'in-planning' }], 1)).toBe('planned');
  });

  it('steps a group into a column only some of its cards take', () => {
    const held = { ...free, column: 'blocked', openQuestions: ['ARC-Q0001'] } as const;
    const loose = { ...free, column: 'blocked' } as const;
    expect(groupStepTarget([held], 1)).toBe('not-needed');
    expect(groupStepTarget([held, loose], 1)).toBe('done');
  });

  it('never steps into a hidden column', () => {
    const blocked = { ...free, column: 'blocked' } as const;
    const done = { ...free, column: 'done' } as const;
    expect(stepTarget(done, 1)).toBe('not-needed');
    expect(stepTarget(done, 1, new Set(['not-needed']))).toBeNull();
    expect(stepTarget(blocked, 1, new Set(['done']))).toBe('not-needed');
    expect(groupStepTarget([done], 1, new Set(['not-needed']))).toBeNull();
    expect(stepTarget({ ...free, column: 'not-needed' }, -1, new Set(['done']))).toBe('blocked');
  });

  it('stops a group at both edges and leaves Waiting to Planned', () => {
    expect(groupStepTarget([free, free], -1)).toBeNull();
    expect(groupStepTarget([{ ...free, column: 'not-needed' }], 1)).toBeNull();
    expect(groupStepTarget([], 1)).toBeNull();
    const waiting = { ...free, column: 'waiting', dependsOpen: ['ARC-0002'] } as const;
    expect(groupStepTarget([waiting, waiting], 1)).toBe('planned');
    expect(groupStepTarget([waiting], -1)).toBe('backlog');
  });
});
