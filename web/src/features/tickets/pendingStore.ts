import { useSyncExternalStore } from 'react';

export interface DeleteItem {
  key: string;
  version: number;
}

export interface Pending extends DeleteItem {
  // The request once it left, so a ticket is never sent twice.
  sent: Promise<string | null> | null;
}

// The tickets that were deleted from the screen and wait for their toast to end.
export const pending = new Map<string, Pending>();
const listeners = new Set<() => void>();
let snapshot: ReadonlySet<string> = new Set();

export function publish() {
  snapshot = new Set(pending.keys());
  for (const listener of listeners) listener();
}

function subscribe(listener: () => void) {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

// Tests start without pending deletes.
export function forgetPendingDeletes() {
  if (pending.size === 0) return;
  pending.clear();
  publish();
}

// The keys of the tickets hidden while their delete waits.
export function usePendingDeleteKeys(): ReadonlySet<string> {
  return useSyncExternalStore(
    subscribe,
    () => snapshot,
    () => snapshot,
  );
}
