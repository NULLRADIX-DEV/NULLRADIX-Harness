import { COLUMNS } from '../tickets/labels';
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

// The next column in a direction that takes the card, or null at the edge.
export function stepTarget(card: Dragged, direction: 1 | -1): Column | null {
  const from = COLUMNS.indexOf(card.column);
  for (let at = from + direction; at >= 0 && at < COLUMNS.length; at += direction) {
    const column = COLUMNS[at];
    if (column !== undefined && canDrop(card, column)) return column;
  }
  return null;
}
