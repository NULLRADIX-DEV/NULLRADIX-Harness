import { localValue, type LocalValue } from '../../../shared/lib/localSetting';

export const QUESTION_RUN_PREFIX = 'nullradix-question-draft-';

// The last question draft run of a board, with the drafts of it that already became questions.
export interface StoredQuestionRun {
  runId: string;
  path: string;
  title: string;
  // when the person pressed Find, for the elapsed time
  startedAt: number;
  // positions in the run's drafts, so a reload does not offer them again
  done: number[];
}

// Junk in the storage is no run.
function parse(raw: string | null): StoredQuestionRun | null {
  if (raw === null) return null;
  try {
    const value: unknown = JSON.parse(raw);
    if (typeof value !== 'object' || value === null) return null;
    const { runId, path, title, startedAt, done } = value as Record<string, unknown>;
    if (typeof runId !== 'string' || runId === '') return null;
    if (typeof path !== 'string' || typeof title !== 'string') return null;
    if (typeof startedAt !== 'number') return null;
    const kept = Array.isArray(done)
      ? done.filter((at): at is number => Number.isInteger(at) && (at as number) >= 0)
      : [];
    return { runId, path, title, startedAt, done: kept };
  } catch {
    return null;
  }
}

const stores = new Map<string, LocalValue<StoredQuestionRun | null>>();

function storeOf(boardId: string): LocalValue<StoredQuestionRun | null> {
  let store = stores.get(boardId);
  if (store === undefined) {
    store = localValue<StoredQuestionRun | null>(`${QUESTION_RUN_PREFIX}${boardId}`, {
      parse,
      serialize: (value) => (value === null ? null : JSON.stringify(value)),
    });
    stores.set(boardId, store);
  }
  return store;
}

export function storedQuestionRun(boardId: string): StoredQuestionRun | null {
  return storeOf(boardId).get();
}

// The stored run of a board, renewed when it is kept or forgotten.
export function useStoredQuestionRun(boardId: string): StoredQuestionRun | null {
  return storeOf(boardId).use();
}

// A newer run of the board replaces the older one, so a reload never resumes the wrong one.
export function keepQuestionRun(boardId: string, run: Omit<StoredQuestionRun, 'done'>): void {
  storeOf(boardId).set({ ...run, done: [] });
}

// Only the run this dialog knows goes; another tab may have stored a newer one.
export function forgetQuestionRun(boardId: string, runId: string): void {
  const store = storeOf(boardId);
  if (store.get()?.runId === runId) store.set(null);
}

export function markQuestionsDone(boardId: string, runId: string, positions: number[]): void {
  const store = storeOf(boardId);
  const kept = store.get();
  if (kept?.runId !== runId) return;
  store.set({ ...kept, done: [...new Set([...kept.done, ...positions])].sort((a, b) => a - b) });
}
