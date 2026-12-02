import type { QueryClient } from '@tanstack/react-query';
import { ticketKeys, type TicketCard } from '../tickets/queries';

// Reads and writes the cards of a board in the query cache, for optimistic changes.
export function cardCache(queryClient: QueryClient, boardId: string) {
  const listKey = ticketKeys.list(boardId);
  return {
    listKey,
    cardOf: (key: string) =>
      queryClient.getQueryData<TicketCard[]>(listKey)?.find((card) => card.key === key),
    put: (card: TicketCard) => {
      queryClient.setQueryData<TicketCard[]>(listKey, (cards) =>
        cards?.map((other) => (other.key === card.key ? card : other)),
      );
    },
  };
}
