import { useSyncExternalStore } from 'react';

export interface LocalSetting<T extends string> {
  get: () => T;
  set: (value: T) => void;
  use: () => T;
}

// A choice kept in this browser; blocked storage keeps it for the visit.
export function localSetting<T extends string>(
  key: string,
  values: readonly T[],
  fallback: T,
): LocalSetting<T> {
  const listeners = new Set<() => void>();
  // only set while the storage refused the value
  let unsaved: T | undefined;
  const isValue = (raw: unknown): raw is T => values.some((value) => value === raw);
  function get(): T {
    if (unsaved !== undefined) return unsaved;
    try {
      const raw = window.localStorage.getItem(key);
      return isValue(raw) ? raw : fallback;
    } catch {
      return fallback;
    }
  }
  function set(value: T) {
    try {
      window.localStorage.setItem(key, value);
      unsaved = undefined;
    } catch {
      unsaved = value;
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
