import { useQueryClient, type Query } from '@tanstack/react-query';
import { useEffect, useState } from 'react';
import { COLUMN_LABELS } from '../../features/tickets/labels';
import { ticketKeys, type TicketCard } from '../../features/tickets/queries';

export const DEDUPE_MS = 5_000;

type Columns = ReadonlyMap<string, TicketCard['column']>;

// Sentences for tickets whose column differs from the earlier list; new tickets are not moves.
export function announcements(previous: Columns, cards: readonly TicketCard[]): string[] {
  const lines: string[] = [];
  for (const card of cards) {
    const before = previous.get(card.key);
    if (before !== undefined && before !== card.column) {
      lines.push(`${card.key} moved to ${COLUMN_LABELS[card.column]}`);
    }
  }
  return lines;
}

function columnsOf(cards: readonly TicketCard[]): Columns {
  return new Map(cards.map((card) => [card.key, card.column]));
}

function isCardList(data: unknown): data is TicketCard[] {
  return Array.isArray(data);
}

// One polite live region; it reads moves seen when a board's card list changes.
export function ChangeAnnouncer() {
  const queryClient = useQueryClient();
  const [text, setText] = useState('');
  useEffect(() => {
    const known = new Map<string, Columns>();
    const spoken = new Map<string, number>();
    const listKey = ticketKeys.lists();
    return queryClient.getQueryCache().subscribe((event) => {
      if (event.type !== 'updated' || event.action.type !== 'success') return;
      const query = event.query as Query;
      const { queryHash, queryKey, state } = query;
      if (listKey.some((part, index) => queryKey[index] !== part) || !isCardList(state.data)) {
        return;
      }
      const previous = known.get(queryHash);
      known.set(queryHash, columnsOf(state.data));
      // a move made here shows its own toast
      if (!previous || queryClient.isMutating() > 0) return;
      const now = Date.now();
      const fresh = announcements(previous, state.data).filter((line) => {
        const last = spoken.get(line);
        return last === undefined || now - last > DEDUPE_MS;
      });
      for (const line of fresh) spoken.set(line, now);
      if (fresh.length > 0) setText(fresh.join('. '));
    });
  }, [queryClient]);
  return (
    <div
      className="visually-hidden"

      aria-live="polite"
      data-testid="change-announcer"
    >
      {text}
    </div>
  );
}
