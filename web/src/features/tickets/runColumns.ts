import type { Column } from './queries';

// The run a person's move into a column starts: work in In progress, a plan in In planning.
export function runOf(column: Column): 'work' | 'plan' | null {
  if (column === 'in-progress') return 'work';
  return column === 'in-planning' ? 'plan' : null;
}

export function startsRun(column: Column): boolean {
  return runOf(column) !== null;
}

// An Undo would start a run again or leave one going, so it needs no run column at either end.
export function undoable(target: Column, previous: readonly Column[]): boolean {
  return !startsRun(target) && !previous.some(startsRun);
}
