import { useQueryClient } from '@tanstack/react-query';
import { useToast } from '../../shared/ui/Toast';
import { PRIORITY_LABELS } from '../tickets/labels';
import {
  useUpdateTicket,
  type Priority,
  type TicketCard,
  type TicketChange,
} from '../tickets/queries';
import { cardCache } from './cardCache';
import { ticketProblem } from './messages';

export interface CardEdit {
  rename: (card: TicketCard, title: string) => Promise<boolean>;
  setPriority: (card: TicketCard, priority: Priority) => Promise<boolean>;
  setLabels: (card: TicketCard, labels: readonly string[]) => Promise<boolean>;
  knownLabels: () => string[];
}

// Changes of one field right on a card, with the panel's update, version and Undo toast.
export function useCardEdit(boardId: string): CardEdit {
  const queryClient = useQueryClient();
  const { mutateAsync } = useUpdateTicket();
  const toast = useToast();
  const { cardOf, put, listKey } = cardCache(queryClient, boardId);

  async function save(card: TicketCard, change: TicketChange, undoing = false): Promise<boolean> {
    const current = cardOf(card.key) ?? card;
    try {
      const { ticket } = await mutateAsync({ key: card.key, version: current.version, change });
      put({
        ...(cardOf(card.key) ?? current),
        title: ticket.title,
        priority: ticket.priority,
        labels: ticket.labels,
        version: ticket.version,
      });
      return true;
    } catch (error) {
      toast({
        message: undoing
          ? `Could not undo the change of ${card.key}.`
          : (ticketProblem(error, current) ?? `Could not change ${card.key}.`),
        tone: 'danger',
      });
      return false;
    }
  }

  async function setPriority(card: TicketCard, priority: Priority, undoing = false) {
    const previous = (cardOf(card.key) ?? card).priority;
    const saved = await save(card, { priority }, undoing);
    if (saved) {
      toast({
        message: `${card.key} priority set to ${PRIORITY_LABELS[priority]}`,
        action: {
          label: 'Undo',
          onAction: () => {
            void setPriority(card, previous, true);
          },
        },
      });
    }
    return saved;
  }

  async function setLabels(card: TicketCard, labels: readonly string[], undoing = false) {
    const previous = (cardOf(card.key) ?? card).labels;
    const saved = await save(card, { labels: [...labels] }, undoing);
    if (saved) {
      toast({
        message: `${card.key} labels updated`,
        action: {
          label: 'Undo',
          onAction: () => {
            void setLabels(card, previous, true);
          },
        },
      });
    }
    return saved;
  }

  return {
    knownLabels: () => [
      ...new Set((queryClient.getQueryData<TicketCard[]>(listKey) ?? []).flatMap((c) => c.labels)),
    ],
    setLabels: (card, labels) => setLabels(card, labels),
    rename: (card, title) => save(card, { title }),
    setPriority: (card, priority) => setPriority(card, priority),
  };
}
