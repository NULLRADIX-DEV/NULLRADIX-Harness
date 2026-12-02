import { useEffect, useSyncExternalStore } from 'react';

// The selected card keys; outside React so toggling one card re-renders only that card.
class SelectionStore {
  private selected = new Set<string>();
  private anchor: string | null = null;
  private snapshot: readonly string[] = [];
  private listeners = new Set<() => void>();

  subscribe = (listener: () => void): (() => void) => {
    this.listeners.add(listener);
    return () => {
      this.listeners.delete(listener);
    };
  };

  getSnapshot = (): readonly string[] => this.snapshot;

  has(key: string): boolean {
    return this.selected.has(key);
  }

  toggle(key: string) {
    if (this.selected.has(key)) this.selected.delete(key);
    else this.selected.add(key);
    this.anchor = key;
    this.publish();
  }

  // Selects from the anchor to `key` within `order`; without a selected anchor in it, a toggle.
  range(key: string, order: readonly string[]) {
    const from = this.anchor === null ? -1 : order.indexOf(this.anchor);
    const to = order.indexOf(key);
    if (from < 0 || to < 0 || this.anchor === null || !this.selected.has(this.anchor)) {
      this.toggle(key);
      return;
    }
    for (const between of order.slice(Math.min(from, to), Math.max(from, to) + 1)) {
      this.selected.add(between);
    }
    this.publish();
  }

  replace(keys: readonly string[]) {
    this.selected = new Set(keys);
    this.anchor = null;
    this.publish();
  }

  // Drops keys that are no longer on the board.
  retain(present: ReadonlySet<string>) {
    const kept = [...this.selected].filter((key) => present.has(key));
    if (kept.length !== this.selected.size) this.replace(kept);
  }

  clear() {
    if (this.selected.size === 0) return;
    this.replace([]);
  }

  private publish() {
    this.snapshot = [...this.selected];
    for (const listener of this.listeners) listener();
  }
}

export const selection = new SelectionStore();

export function useSelectedKeys(): readonly string[] {
  return useSyncExternalStore(selection.subscribe, selection.getSnapshot);
}

export function useIsSelected(key: string): boolean {
  return useSyncExternalStore(selection.subscribe, () => selection.has(key));
}

// Clears the selection when `scope` changes and when the board goes away.
export function useClearSelectionOn(scope: string) {
  useEffect(() => {
    selection.clear();
    return () => {
      selection.clear();
    };
  }, [scope]);
}
