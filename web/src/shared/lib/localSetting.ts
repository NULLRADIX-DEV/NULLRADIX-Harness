import { useSyncExternalStore } from 'react';

export interface LocalValue<T> {
  get: () => T;
  set: (value: T) => void;
  use: () => T;
}

export interface LocalCodec<T> {
  // raw is null when nothing is stored; junk must come back as the default
  parse: (raw: string | null) => T;
  // null removes the key
  serialize: (value: T) => string | null;
}

// A value kept in this browser; blocked storage keeps it for the visit.
export function localValue<T>(key: string, codec: LocalCodec<T>): LocalValue<T> {
  const listeners = new Set<() => void>();
  // only set while the storage refused the value
  let unsaved: { value: T } | undefined;
  // parsed again only when the stored string changed, so objects keep their identity
  let cache: { raw: string | null; value: T } | undefined;
  function read(): string | null {
    try {
      return window.localStorage.getItem(key);
    } catch {
      return null;
    }
  }
  function get(): T {
    if (unsaved) return unsaved.value;
    const raw = read();
    if (cache?.raw === raw) return cache.value;
    cache = { raw, value: codec.parse(raw) };
    return cache.value;
  }
  function set(value: T) {
    const raw = codec.serialize(value);
    try {
      if (raw === null) window.localStorage.removeItem(key);
      else window.localStorage.setItem(key, raw);
      unsaved = undefined;
    } catch {
      unsaved = { value };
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

export type LocalSetting<T extends string> = LocalValue<T>;

// A choice among fixed strings kept in this browser.
export function localSetting<T extends string>(
  key: string,
  values: readonly T[],
  fallback: T,
): LocalSetting<T> {
  const isValue = (raw: unknown): raw is T => values.some((value) => value === raw);
  return localValue<T>(key, {
    parse: (raw) => (isValue(raw) ? raw : fallback),
    serialize: (value) => value,
  });
}
