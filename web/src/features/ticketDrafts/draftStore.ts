import { useSyncExternalStore } from 'react';
import { localValue, type LocalValue } from '../../shared/lib/localSetting';

export const DRAFT_STORAGE_PREFIX = 'nullradix-ticket-draft-';

// The document a run was started for, with the title the toast names.
export interface DraftDocument {
  path: string;
  title: string;
}

// The last draft run of a board; a run of a document keeps the document too.
export interface StoredRun {
  runId: string;
  document: DraftDocument | null;
}

// A text run is stored as its bare id, as before documents; a document run as JSON.
function parse(raw: string | null): StoredRun | null {
  if (raw === null || raw.trim() === '') return null;
  if (!raw.startsWith('{')) return { runId: raw, document: null };
  try {
    const value: unknown = JSON.parse(raw);
    if (typeof value !== 'object' || value === null) return null;
    const { runId, document } = value as Record<string, unknown>;
    if (typeof runId !== 'string' || runId === '') return null;
    if (typeof document !== 'object' || document === null) return { runId, document: null };
    const { path, title } = document as Record<string, unknown>;
    if (typeof path !== 'string' || typeof title !== 'string') return { runId, document: null };
    return { runId, document: { path, title } };
  } catch {
    return null;
  }
}

function serialize(run: StoredRun | null): string | null {
  if (run === null) return null;
  return run.document === null ? run.runId : JSON.stringify(run);
}

const stores = new Map<string, LocalValue<StoredRun | null>>();
const anyChange = new Set<() => void>();

function storeOf(boardId: string): LocalValue<StoredRun | null> {
  let store = stores.get(boardId);
  if (store === undefined) {
    store = localValue<StoredRun | null>(`${DRAFT_STORAGE_PREFIX}${boardId}`, { parse, serialize });
    stores.set(boardId, store);
  }
  return store;
}

export function storedRun(boardId: string): StoredRun | null {
  return storeOf(boardId).get();
}

export function storedDraft(boardId: string): string | null {
  return storedRun(boardId)?.runId ?? null;
}

// The stored run of a board, renewed when it is kept or forgotten.
export function useStoredRun(boardId: string): StoredRun | null {
  return storeOf(boardId).use();
}

// The last draft run of a board is kept in this browser, so a reload resumes the review.
export function keepDraft(boardId: string, runId: string, document: DraftDocument | null = null) {
  storeOf(boardId).set({ runId, document });
  for (const listener of anyChange) listener();
}

// Only the run this dialog knows goes; another tab may have stored a newer one.
export function forgetDraft(boardId: string, runId: string): void {
  const store = storeOf(boardId);
  if (store.get()?.runId !== runId) return;
  store.set(null);
  for (const listener of anyChange) listener();
}

// The ids of the boards whose kept draft is of a document, in this browser, comma separated.
function documentBoards(): string {
  const found = new Set<string>();
  try {
    for (let at = 0; at < window.localStorage.length; at += 1) {
      const key = window.localStorage.key(at);
      if (key?.startsWith(DRAFT_STORAGE_PREFIX) === true) {
        found.add(key.slice(DRAFT_STORAGE_PREFIX.length));
      }
    }
  } catch {
    // storage that cannot be listed leaves the boards this visit kept
  }
  for (const id of stores.keys()) found.add(id);
  return [...found]
    .filter((id) => storedRun(id)?.document != null)
    .sort()
    .join(',');
}

// The boards with a kept draft of a document, renewed when one is kept or forgotten.
export function useDocumentBoards(): string[] {
  const ids = useSyncExternalStore((listener) => {
    anyChange.add(listener);
    // another tab keeps or forgets a draft
    const onStorage = (event: StorageEvent) => {
      if (event.key === null || event.key.startsWith(DRAFT_STORAGE_PREFIX)) listener();
    };
    window.addEventListener('storage', onStorage);
    return () => {
      anyChange.delete(listener);
      window.removeEventListener('storage', onStorage);
    };
  }, documentBoards);
  return ids === '' ? [] : ids.split(',');
}

// The runs whose review a dialog shows, so the ready toast stays away from them.
const shown = new Map<string, number>();

export function showRun(runId: string): () => void {
  shown.set(runId, (shown.get(runId) ?? 0) + 1);
  return () => {
    const left = (shown.get(runId) ?? 1) - 1;
    if (left <= 0) shown.delete(runId);
    else shown.set(runId, left);
  };
}

export function isShown(runId: string): boolean {
  return shown.has(runId);
}
