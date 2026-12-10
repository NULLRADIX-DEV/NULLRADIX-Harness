import { localValue, type LocalValue } from '../../shared/lib/localSetting';

export const DRAFT_STORAGE_PREFIX = 'nullradix-ticket-draft-';

const stores = new Map<string, LocalValue<string | null>>();

// The last draft run of a board is kept in this browser, so a reload resumes the review.
function storeOf(boardId: string): LocalValue<string | null> {
  let store = stores.get(boardId);
  if (store === undefined) {
    store = localValue<string | null>(`${DRAFT_STORAGE_PREFIX}${boardId}`, {
      parse: (raw) => (raw === null || raw.trim() === '' ? null : raw),
      serialize: (value) => value,
    });
    stores.set(boardId, store);
  }
  return store;
}

export function storedDraft(boardId: string): string | null {
  return storeOf(boardId).get();
}

export function keepDraft(boardId: string, runId: string): void {
  storeOf(boardId).set(runId);
}

// Only the run this dialog knows goes; another tab may have stored a newer one.
export function forgetDraft(boardId: string, runId: string): void {
  const store = storeOf(boardId);
  if (store.get() === runId) store.set(null);
}
