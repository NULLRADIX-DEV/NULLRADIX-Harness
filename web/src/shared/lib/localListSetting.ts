import { useSyncExternalStore } from 'react';

export interface LocalListSetting<T extends string> {
  get: () => readonly T[];
  set: (list: readonly T[]) => void;
  use: () => readonly T[];
}

// A list of choices kept in this browser; blocked storage keeps it for the visit.
export function localListSetting<T extends string>(
  key: string,
  values: readonly T[],
): LocalListSetting<T> {
  const listeners = new Set<() => void>();
  const none: readonly T[] = [];
  // only set while the storage refused the list
  let unsaved: readonly T[] | undefined;
  // the last text read and its list, so an unchanged text gives the same array
  let seen: string | null | undefined;
  let seenList = none;
  const known = (list: readonly unknown[]): T[] => values.filter((value) => list.includes(value));

  function parse(raw: string | null): readonly T[] {
    if (raw === null) return none;
    try {
      const parsed: unknown = JSON.parse(raw);
      return Array.isArray(parsed) ? known(parsed) : none;
    } catch {
      return none;
    }
  }

  function get(): readonly T[] {
    if (unsaved !== undefined) return unsaved;
    let raw: string | null;
    try {
      raw = window.localStorage.getItem(key);
    } catch {
      return none;
    }
    if (raw !== seen) {
      seen = raw;
      seenList = parse(raw);
    }
    return seenList;
  }

  function set(list: readonly T[]) {
    const next = known(list);
    try {
      window.localStorage.setItem(key, JSON.stringify(next));
      unsaved = undefined;
    } catch {
      unsaved = next;
    }
    for (const listener of listeners) listener();
  }

  function subscribe(listener: () => void) {
    listeners.add(listener);
    return () => {
      listeners.delete(listener);
    };
  }

  return { get, set, use: () => useSyncExternalStore(subscribe, get) };
}
