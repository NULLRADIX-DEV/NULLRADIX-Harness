import { localValue, type LocalValue } from '../../../shared/lib/localSetting';

export const REVISION_STORAGE_PREFIX = 'nullradix-doc-revision-';

// A revision whose stored text is longer than this is not kept, so a reload cannot resume it.
export const STORED_MAX = 256 * 1024;

// What the start answered, with the instruction and the time the person pressed Start.
export interface StoredRevision {
  runId: string;
  path: string;
  startLine: number;
  endLine: number;
  hash: string;
  original: string;
  instruction: string;
  startedAt: number;
}

function isLine(value: unknown): value is number {
  return typeof value === 'number' && Number.isInteger(value) && value >= 1;
}

// Junk in the storage is no revision.
function parse(raw: string | null): StoredRevision | null {
  if (raw === null) return null;
  try {
    const value: unknown = JSON.parse(raw);
    if (typeof value !== 'object' || value === null) return null;
    const found = value as Record<string, unknown>;
    const { runId, path, startLine, endLine, hash, original, instruction, startedAt } = found;
    if (
      typeof runId !== 'string' ||
      typeof path !== 'string' ||
      !isLine(startLine) ||
      !isLine(endLine) ||
      typeof hash !== 'string' ||
      typeof original !== 'string' ||
      typeof instruction !== 'string' ||
      typeof startedAt !== 'number'
    ) {
      return null;
    }
    return { runId, path, startLine, endLine, hash, original, instruction, startedAt };
  } catch {
    return null;
  }
}

const stores = new Map<string, LocalValue<StoredRevision | null>>();

// The running revision of a board is kept in this browser, so a reload resumes the dialog.
function storeOf(boardId: string): LocalValue<StoredRevision | null> {
  let store = stores.get(boardId);
  if (store === undefined) {
    store = localValue<StoredRevision | null>(`${REVISION_STORAGE_PREFIX}${boardId}`, {
      parse,
      serialize: (value) => (value === null ? null : JSON.stringify(value)),
    });
    stores.set(boardId, store);
  }
  return store;
}

export function storedRevision(boardId: string): StoredRevision | null {
  return storeOf(boardId).get();
}

// An older revision of the board goes either way, so a reload never resumes the wrong one.
export function keepRevision(boardId: string, revision: StoredRevision): void {
  const store = storeOf(boardId);
  store.set(JSON.stringify(revision).length > STORED_MAX ? null : revision);
}

// Only the run this dialog knows goes; another tab may have stored a newer one.
export function forgetRevision(boardId: string, runId: string): void {
  const store = storeOf(boardId);
  if (store.get()?.runId === runId) store.set(null);
}

// The kept revision of a board, renewed when it is kept or forgotten.
export function useStoredRevision(boardId: string): StoredRevision | null {
  return storeOf(boardId).use();
}
