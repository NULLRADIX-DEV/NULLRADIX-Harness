import { useQuery, useQueryClient, type QueryClient } from '@tanstack/react-query';
import { useCallback } from 'react';
import { ApiProblemError, isVersionConflict } from '../../shared/api/errors';
import { runLimited } from '../../shared/lib/runLimited';
import { useToast, type ToastOptions } from '../../shared/ui/Toast';
import { partialMessage } from '../board/bulkRules';
import { boardKeys } from '../boards/queries';
import { cardsQuery, deleteTicketNow, ticketKeys, type TicketCard } from './queries';
import {
  pending,
  publish,
  usePendingDeleteKeys,
  type DeleteItem,
  type Pending,
  type Refusal,
} from './pendingStore';

// How many deletes go out at once when a toast closes.
const CONCURRENCY = 4;

let listening = false;

// Sends a delete once, with keepalive so a send in flight outlives the page; null means deleted.
function send(item: Pending): Promise<Refusal | null> {
  item.sent ??= attempt(item);
  return item.sent;
}

async function attempt({ key, version }: DeleteItem): Promise<Refusal | null> {
  try {
    await deleteTicketNow(key, version, { keepalive: true });
    return null;
  } catch (error) {
    // already gone counts as deleted
    if (error instanceof ApiProblemError && error.status === 404) return null;
    if (isVersionConflict(error)) {
      return {
        message: `${key} changed meanwhile and was not deleted.`,
        note: 'changed meanwhile',
      };
    }
    const detailed = error instanceof ApiProblemError && error.status < 500 && error.status !== 401;
    const reason = detailed ? error.detail : 'the daemon could not delete it';
    return { message: `${key} was not deleted: ${reason}`, note: reason };
  }
}

// The page closing cannot wait for the toast; a killed page or a quit Tauri shell never fires this.
function sendAllOnClose() {
  for (const item of pending.values()) void send(item);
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

// After Undo the card comes back a moment later; the focus goes to it unless the person moved on.
function focusCardOnceBack(key: string, attempts = 10) {
  window.setTimeout(() => {
    if (document.activeElement !== document.body && document.activeElement !== null) return;
    const card = document.querySelector<HTMLElement>(`[data-key="${key}"] .db-card-open`);
    if (card) card.focus();
    else if (attempts > 1) focusCardOnceBack(key, attempts - 1);
  }, 30);
}

interface Result {
  item: Pending;
  // why the ticket was not deleted, or null when it is gone
  reason: Refusal | null;
}

// Hides the tickets behind a toast with Undo; the delete goes out when the toast ends without it.
export function useScheduleDelete() {
  const queryClient = useQueryClient();
  const toast = useToast();
  return useCallback(
    (items: readonly DeleteItem[], message: string) => {
      // a ticket that already waits for its delete is not sent twice
      const mine = items
        .filter((item) => !pending.has(item.key))
        .map((item): Pending => ({ ...item, sent: null }));
      if (mine.length === 0) return;
      listen();
      for (const item of mine) pending.set(item.key, item);
      publish();

      const release = (back: readonly string[] = []) => {
        for (const item of mine) pending.delete(item.key);
        publish();
        if (back[0] !== undefined) focusCardOnceBack(back[0]);
      };

      // Lists of boards off screen are not refetched; they must not bring a deleted card back.
      const forget = (keys: readonly string[]) => {
        queryClient.setQueriesData<TicketCard[]>({ queryKey: ticketKeys.lists() }, (cards) =>
          cards?.filter((card) => !keys.includes(card.key)),
        );
      };

      // A deleted ticket stays hidden until the lists dropped it, a refused one returns.
      const settle = async (results: readonly Result[], undone: boolean) => {
        const gone = results.filter((r) => r.reason === null).map((r) => r.item.key);
        const refused = results.flatMap((r) =>
          r.reason === null ? [] : [{ ...r, reason: r.reason }],
        );
        forget(gone);
        if (undone) for (const key of gone) toast({ message: `${key} was already deleted` });
        else if (refused[0] !== undefined && refused.length === 1)
          toast({ message: refused[0].reason.message, tone: 'danger' });
        else if (refused.length > 1) {
          // one toast for the whole batch
          const tally = {
            ok: gone.length,
            failed: refused.map((r) => r.item.key),
            skipped: [],
            notes: refused.map((r) => `${r.item.key}: ${r.reason.note}`),
          };
          toast({ message: partialMessage('Deleted', tally), tone: 'danger' });
        }
        const returning = refused.map((r) => r.item.key);
        try {
          await refetch(queryClient, returning);
        } finally {
          release(undone ? returning : []);
        }
      };

      const commit = async () => {
        const results = await runLimited(mine, CONCURRENCY, async (item) => ({
          item,
          reason: await send(item),
        }));
        await settle(results, false);
      };

      // A delete that already left with the page cannot be taken back; its answer decides.
      const undo = async () => {
        const left = mine.filter((item) => item.sent !== null);
        if (left.length === 0) {
          release(mine.map((item) => item.key));
          return;
        }
        const results = await Promise.all(
          left.map(async (item) => ({ item, reason: await send(item) })),
        );
        await settle(results, true);
      };

      const options: ToastOptions = {
        message,
        action: {
          label: 'Undo',
          onAction: () => {
            void undo();
          },
        },
        focusAction: true,
        onLeave: () => {
          void commit();
        },
      };
      toast(options);
    },
    [queryClient, toast],
  );
}
