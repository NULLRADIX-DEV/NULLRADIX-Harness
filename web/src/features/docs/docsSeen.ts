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

function subscribe(listener: () => void): () => void {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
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
export function saveSeen(boardId: string, modifiedAt: number): void {
  const before = readSeen(boardId);
  if (before !== null && before >= modifiedAt) return;
  try {
    window.localStorage.setItem(`${SEEN_PREFIX}${boardId}`, String(modifiedAt));
    unsaved.delete(boardId);
  } catch {
    unsaved.set(boardId, modifiedAt);
  }
  for (const listener of listeners) listener();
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
  if (since === null && newest !== null) setSince(newest);
  useEffect(() => {
    if (newest !== null) saveSeen(boardId, newest);
  }, [boardId, newest]);
  return since;
}
