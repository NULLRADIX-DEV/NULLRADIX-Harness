import { useEffect, useState, useSyncExternalStore } from 'react';
import type { DocItem } from './queries';

const SEEN_PREFIX = 'nullradix-docs-seen-';

const listeners = new Set<() => void>();
// what the storage refused to keep, so this visit still knows
const unsaved = new Map<string, number>();

// Forgets times kept only for this visit; tests call it between cases.
export function forgetUnsavedSeen(): void {
  unsaved.clear();
}

function notify(): void {
  for (const listener of listeners) listener();
}

// Another tab saved a time: a cleared storage has no key.
function onStorage(event: StorageEvent): void {
  if (event.key === null || event.key.startsWith(SEEN_PREFIX)) notify();
}

function subscribe(listener: () => void): () => void {
  if (listeners.size === 0) window.addEventListener('storage', onStorage);
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
    if (listeners.size === 0) window.removeEventListener('storage', onStorage);
  };
}

// A file clock that runs ahead must not hide the changes that come after it.
export const SEEN_MARGIN_MS = 5 * 60_000;

function capped(time: number): number {
  return Math.min(time, Date.now() + SEEN_MARGIN_MS);
}

// The newest change time the person has seen on the board; null before a first visit.
export function readSeen(boardId: string): number | null {
  const kept = unsaved.get(boardId);
  if (kept !== undefined) return kept;
  try {
    const raw = window.localStorage.getItem(`${SEEN_PREFIX}${boardId}`);
    // an empty string reads as 0, which is no time that was ever saved
    const value = raw === null || raw.trim() === '' ? Number.NaN : Number(raw);
    return Number.isSafeInteger(value) && value >= 0 ? value : null;
  } catch {
    return null;
  }
}

// Only a newer time is kept, so a document that goes away never marks the others as new.
export function saveSeen(boardId: string, changedAt: number): void {
  const modifiedAt = capped(changedAt);
  const before = readSeen(boardId);
  if (before !== null && before >= modifiedAt) return;
  try {
    window.localStorage.setItem(`${SEEN_PREFIX}${boardId}`, String(modifiedAt));
    unsaved.delete(boardId);
  } catch {
    unsaved.set(boardId, modifiedAt);
  }
  notify();
}

// The newest change time among the documents; null when there are none.
export function newestModified(docs: readonly Pick<DocItem, 'modifiedAt'>[]): number | null {
  return docs.reduce<number | null>(
    (newest, doc) => (newest === null || doc.modifiedAt > newest ? doc.modifiedAt : newest),
    null,
  );
}

// How many documents changed after the time; none before a first visit.
export function countNewer(
  docs: readonly Pick<DocItem, 'modifiedAt'>[],
  seen: number | null,
): number {
  return seen === null ? 0 : docs.filter((doc) => doc.modifiedAt > seen).length;
}

// The saved time of a board, read again when the docs page saves a newer one.
export function useSeen(boardId: string | null): number | null {
  return useSyncExternalStore(subscribe, () => (boardId === null ? null : readSeen(boardId)));
}

// The time seen when the visit began, kept so the dots stay; a first visit marks nothing there.
export function useVisitSeen(
  boardId: string,
  docs: readonly Pick<DocItem, 'modifiedAt'>[] | undefined,
): number | null {
  const [since, setSince] = useState<number | null>(() => readSeen(boardId));
  const newest = docs === undefined ? null : (newestModified(docs) ?? 0);
  if (since === null && newest !== null) setSince(capped(newest));
  useEffect(() => {
    if (newest !== null) saveSeen(boardId, newest);
  }, [boardId, newest]);
  return since;
}
