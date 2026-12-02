import { byColumn } from '../tickets/labels';
import type { TicketCard } from '../tickets/queries';

export interface Neighbours {
  previous: string | null;
  next: string | null;
}

// The tickets above and below one in its column, in the order the board shows them.
export function columnNeighbours(
  cards: readonly Pick<TicketCard, 'key' | 'column'>[] | undefined,
  key: string | null,
): Neighbours {
  const none = { previous: null, next: null };
  const card = cards?.find((other) => other.key === key);
  if (!cards || !card) return none;
  const column = byColumn(cards).get(card.column) ?? [];
  const at = column.findIndex((other) => other.key === key);
  return { previous: column[at - 1]?.key ?? null, next: column[at + 1]?.key ?? null };
}
