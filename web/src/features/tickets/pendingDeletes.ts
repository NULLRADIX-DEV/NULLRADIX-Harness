import { useQuery, useQueryClient, type QueryClient } from '@tanstack/react-query';
import { useCallback } from 'react';
import { ApiProblemError, isVersionConflict } from '../../shared/api/errors';
import { problemMessage } from '../../shared/api/problemMessage';
import { runLimited } from '../../shared/lib/runLimited';
import { useToast, type ToastOptions } from '../../shared/ui/Toast';
import { boardKeys } from '../boards/queries';
import { cardsQuery, deleteTicketNow, ticketKeys, type TicketCard } from './queries';
import {
  pending,
  publish,
  usePendingDeleteKeys,
  type DeleteItem,
  type Pending,
} from './pendingStore';

// How many deletes go out at once when a toast closes.
const CONCURRENCY = 4;

let listening = false;

// Sends a delete once; the answer is the reason it was refused, or null when the ticket is gone.
function send(item: Pending, keepalive: boolean): Promise<string | null> {
  item.sent ??= attempt(item, keepalive);
  return item.sent;
}

async function attempt({ key, version }: DeleteItem, keepalive: boolean): Promise<string | null> {
  try {
    await deleteTicketNow(key, version, keepalive ? { keepalive } : undefined);
    return null;
  } catch (error) {
    // already gone counts as deleted
    if (error instanceof ApiProblemError && error.status === 404) return null;
    if (isVersionConflict(error)) return `${key} changed meanwhile and was not deleted.`;
    const reason = problemMessage(error, {}, 'the daemon could not delete it');
    return `${key} was not deleted: ${reason ?? 'the daemon could not delete it'}`;
  }
}

// The page closing cannot wait for the toast: the deletes go out now and outlive the page.
function sendAllOnClose() {
  for (const item of pending.values()) void send(item, true);
}

function listen() {
  if (listening || typeof window === 'undefined') return;
  listening = true;
  window.addEventListener('pagehide', sendAllOnClose);
}

async function refetch(queryClient: QueryClient, keys: readonly string[]) {
  await Promise.all([
    queryClient.invalidateQueries({ queryKey: ticketKeys.lists() }),
    queryClient.invalidateQueries({ queryKey: boardKeys.all }),
    ...keys.map((key) => queryClient.invalidateQueries({ queryKey: ticketKeys.detail(key) })),
  ]);
}

// The cards of a board without the tickets that are deleted but not yet sent.
export function useBoardCards(boardId: string, enabled = true) {
  const hidden = usePendingDeleteKeys();
  const select = useCallback(
    (cards: TicketCard[]) => (hidden.size === 0 ? cards : cards.filter((c) => !hidden.has(c.key))),
    [hidden],
  );
  return useQuery({ ...cardsQuery(boardId), enabled, select });
}

// Hides the tickets behind a toast with Undo; the delete goes out when the toast ends without it.
export function useScheduleDelete() {
  const queryClient = useQueryClient();
  const toast = useToast();
  return useCallback(
    (items: readonly DeleteItem[], message: string) => {
      listen();
      const mine = items.map((item): Pending => ({ ...item, sent: null }));
      for (const item of mine) pending.set(item.key, item);
      publish();

      const release = (keys: readonly string[]) => {
        for (const key of keys) pending.delete(key);
        publish();
      };

      const commit = async () => {
        const refused: string[] = [];
        const failedKeys: string[] = [];
        await runLimited(mine, CONCURRENCY, async (item) => {
          const reason = await send(item, false);
          if (reason !== null) {
            refused.push(reason);
            failedKeys.push(item.key);
          }
        });
        for (const reason of refused) toast({ message: reason, tone: 'danger' });
        try {
          await refetch(queryClient, failedKeys);
        } finally {
          // a deleted ticket stays hidden until the refetch drops it, a refused one returns
          release(mine.map((item) => item.key));
        }
      };

      const undo = () => {
        const sent = mine.some((item) => item.sent !== null);
        release(mine.map((item) => item.key));
        // a delete that already left with the page cannot be taken back: show what is left
        if (sent) void refetch(queryClient, []);
      };

      const options: ToastOptions = {
        message,
        action: { label: 'Undo', onAction: undo },
        onLeave: () => {
          void commit();
        },
      };
      toast(options);
    },
    [queryClient, toast],
  );
}
