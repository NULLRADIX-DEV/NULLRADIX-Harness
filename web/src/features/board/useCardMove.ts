import { useQueryClient } from '@tanstack/react-query';
import { useToast } from '../../shared/ui/Toast';
import { COLUMN_LABELS } from '../tickets/labels';
import {
  ticketKeys,
  ticketQuery,
  useMoveTicket,
  type Column,
  type TicketCard,
  type TicketStatus,
} from '../tickets/queries';
import { canDrop, statusOf } from './dragRules';
import { ticketProblem } from './messages';

// Moves a card to a column with the panel's rules, optimistically, with the same Undo toast.
export function useCardMove(boardId: string, onOpen: (key: string) => void) {
  const queryClient = useQueryClient();
  const { mutateAsync } = useMoveTicket();
  const toast = useToast();
  const listKey = ticketKeys.list(boardId);

  function cardOf(key: string) {
    return queryClient.getQueryData<TicketCard[]>(listKey)?.find((card) => card.key === key);
  }

  function put(card: TicketCard) {
    queryClient.setQueryData<TicketCard[]>(listKey, (cards) =>
      cards?.map((other) => (other.key === card.key ? card : other)),
    );
  }

  async function apply(key: string, status: TicketStatus, undoing: boolean): Promise<boolean> {
    const card = cardOf(key);
    if (card === undefined) return false;
    await queryClient.cancelQueries({ queryKey: listKey });
    put({ ...card, status, column: status });
    try {
      await mutateAsync({ key, version: card.version, status });
    } catch (error) {
      put(card);
      toast({
        message: undoing
          ? `Could not undo the change of ${key}.`
          : (ticketProblem(error, card) ?? `Could not move ${key}.`),
        tone: 'danger',
      });
      return false;
    }
    toast({
      message: `${key} moved to ${COLUMN_LABELS[status]}`,
      action: {
        label: 'Undo',
        onAction: () => {
          void apply(key, card.status, true);
        },
      },
    });
    return true;
  }

  // Done needs acceptance, so the panel opens for it instead of guessing.
  return async (card: TicketCard, target: Column): Promise<boolean> => {
    const status = statusOf(target);
    const current = cardOf(card.key) ?? card;
    if (status === null || !canDrop(current, target)) return false;
    if (status === 'done') {
      const detail = await queryClient.query(ticketQuery(card.key)).catch(() => null);
      if (detail === null) {
        toast({ message: `Could not load ${card.key}.`, tone: 'danger' });
        return false;
      }
      if (detail.ticket.acceptance.trim() === '') {
        onOpen(card.key);
        toast({ message: `Add an acceptance to move ${card.key} to Done` });
        return false;
      }
    }
    return apply(card.key, status, false);
  };
}
