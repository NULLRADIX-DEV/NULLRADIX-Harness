import { useQueryClient } from '@tanstack/react-query';
import { useToast } from '../../shared/ui/Toast';
import { useProblemToast } from '../../shared/ui/useProblemToast';
import {
  ticketQuery,
  useMoveTicket,
  type Column,
  type TicketCard,
  type TicketStatus,
} from '../tickets/queries';
import { cardCache } from './cardCache';
import { canDrop, movedToast, statusOf } from './dragRules';
import { notUndone, undoBlock } from './lateUndo';
import { ticketProblem } from './messages';

// Moves a card to a column with the panel's rules, optimistically, with the same Undo toast.
export function useCardMove(boardId: string, onOpen: (key: string) => void) {
  const queryClient = useQueryClient();
  const { mutateAsync } = useMoveTicket();
  const toast = useToast();
  const problemToast = useProblemToast();
  const { listKey, cardOf, put } = cardCache(queryClient, boardId);

  async function apply(key: string, status: TicketStatus, undoing: boolean): Promise<boolean> {
    const card = cardOf(key);
    if (card === undefined) return false;
    await queryClient.cancelQueries({ queryKey: listKey });
    put({ ...card, status, column: status });
    try {
      await mutateAsync({ key, version: card.version, status });
    } catch (error) {
      put(card);
      if (undoing) toast({ message: `Could not undo the change of ${key}.`, tone: 'danger' });
      else {
        problemToast(ticketProblem(error, card) ?? `Could not move ${key}.`, error, { boardId });
      }
      return false;
    }
    const { message, undo } = movedToast(key, status, card.status);
    toast({
      message,
      ...(undo
        ? {
            action: {
              label: 'Undo',
              onAction: () => {
                void undoMove(key, card.status);
              },
            },
          }
        : {}),
    });
    return true;
  }

  // Undo checks again: a run may have taken the ticket during the toast.
  async function undoMove(key: string, to: TicketStatus) {
    const block = await undoBlock(queryClient, key);
    if (block !== null) toast({ message: notUndone(key, block) });
    else await apply(key, to, true);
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
