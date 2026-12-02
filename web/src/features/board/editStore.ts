import { useSyncExternalStore } from 'react';

// The card whose title is being edited; one at a time.
class EditStore {
  private editing: string | null = null;
  private listeners = new Set<() => void>();

  subscribe = (listener: () => void): (() => void) => {
    this.listeners.add(listener);
    return () => {
      this.listeners.delete(listener);
    };
  };

  is(key: string): boolean {
    return this.editing === key;
  }

  start(key: string) {
    this.set(key);
  }

  stop(key: string) {
    if (this.editing === key) this.set(null);
  }

  private set(key: string | null) {
    this.editing = key;
    for (const listener of this.listeners) listener();
  }
}

export const cardEdit = new EditStore();

export function useIsEditing(key: string): boolean {
  return useSyncExternalStore(cardEdit.subscribe, () => cardEdit.is(key));
}
