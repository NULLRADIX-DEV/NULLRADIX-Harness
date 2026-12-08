import { COLUMN_LABELS, COLUMNS } from '../tickets/labels';
import { runOf, startsRun, undoable } from '../tickets/runColumns';
import type { Column, TicketStatus } from '../tickets/queries';

interface Dragged {
  column: Column;
  dependsOpen: readonly string[];
  openQuestions: readonly string[];
}

const NONE: ReadonlySet<Column> = new Set();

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

// The next column in a direction that takes a card of the group, never a run or hidden column.
export function groupStepTarget(
  cards: readonly Dragged[],
  direction: 1 | -1,
  hidden: ReadonlySet<Column> = NONE,
): Column | null {
  const first = cards[0];
  if (first === undefined) return null;
  const from = COLUMNS.indexOf(first.column);
  for (let at = from + direction; at >= 0 && at < COLUMNS.length; at += direction) {
    const column = COLUMNS[at];
    if (column === undefined || startsRun(column) || hidden.has(column)) continue;
    if (cards.some((card) => canDrop(card, column))) return column;
  }
  return null;
}

// The next column in a direction that takes the card, never a run or hidden column.
export function stepTarget(
  card: Dragged,
  direction: 1 | -1,
  hidden: ReadonlySet<Column> = NONE,
): Column | null {
  return groupStepTarget([card], direction, hidden);
}

// What a move says; no Undo into or out of a run column, it would start or leave a run.
export function movedToast(
  key: string,
  status: TicketStatus,
  previous: TicketStatus,
): { message: string; undo: boolean } {
  const run = runOf(status);
  const message =
    run === null
      ? `${key} moved to ${COLUMN_LABELS[status]}`
      : `${key} moved to ${COLUMN_LABELS[status]}; the ${run} run started`;
  return { message, undo: undoable(status, [previous]) };
}
