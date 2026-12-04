import { describe, expect, it } from 'vitest';
import { runOf, startsRun, undoable } from './runColumns';

describe('run columns', () => {
  it('names the run that a move into a column starts', () => {
    expect(runOf('in-progress')).toBe('work');
    expect(runOf('in-planning')).toBe('plan');
    for (const column of [
      'backlog',
      'waiting',
      'planned',
      'blocked',
      'done',
      'not-needed',
    ] as const) {
      expect(runOf(column)).toBeNull();
      expect(startsRun(column)).toBe(false);
    }
    expect(startsRun('in-progress')).toBe(true);
    expect(startsRun('in-planning')).toBe(true);
  });

  it('allows an Undo only when neither end of the move is a run column', () => {
    expect(undoable('planned', ['backlog'])).toBe(true);
    expect(undoable('planned', ['backlog', 'blocked'])).toBe(true);
    expect(undoable('in-progress', ['planned'])).toBe(false);
    expect(undoable('in-planning', ['backlog'])).toBe(false);
    expect(undoable('planned', ['in-progress'])).toBe(false);
    expect(undoable('planned', ['backlog', 'in-planning'])).toBe(false);
  });
});
