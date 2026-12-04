import { COLUMN_LABELS, COLUMNS, RUN_COLUMNS } from '../tickets/labels';
import type { Column, TicketStatus } from '../tickets/queries';

interface Dragged {
  column: Column;
  dependsOpen: readonly string[];
  openQuestions: readonly string[];
}

// Waiting is derived from dependencies, so it is no status to move to.
export function statusOf(column: Column): TicketStatus | null {
  return column === 'waiting' ? null : column;
}

// Whether the daemon can accept the move; Done also needs acceptance, which a card lacks.
export function canDrop(card: Dragged, target: Column): boolean {
  if (target === card.column || target === 'waiting') return false;
  const held = card.dependsOpen.length > 0 || card.openQuestions.length > 0;
  return !(held && (target === 'in-progress' || target === 'done'));
}

export function allowedTargets(card: Dragged): Column[] {
  return COLUMNS.filter((column) => canDrop(card, column));
}

export function startsRun(status: TicketStatus): boolean {
  return RUN_COLUMNS.includes(status);
}

// The next column in a direction that takes the card; it never stops in a run column.
export function stepTarget(card: Dragged, direction: 1 | -1): Column | null {
  const from = COLUMNS.indexOf(card.column);
  for (let at = from + direction; at >= 0 && at < COLUMNS.length; at += direction) {
    const column = COLUMNS[at];
    if (column === undefined || (RUN_COLUMNS as readonly Column[]).includes(column)) continue;
    if (canDrop(card, column)) return column;
  }
  return null;
}

// What a move says; no Undo into or out of a run column, it would start or leave a run.
export function movedToast(
  key: string,
  status: TicketStatus,
  previous: TicketStatus,
): { message: string; undo: boolean } {
  const run = status === 'in-progress' ? 'work' : status === 'in-planning' ? 'plan' : null;
  const message =
    run === null
      ? `${key} moved to ${COLUMN_LABELS[status]}`
      : `${key} moved to ${COLUMN_LABELS[status]}; the ${run} run started`;
  return { message, undo: !startsRun(status) && !startsRun(previous) };
}
