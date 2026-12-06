import { useEffect, useRef, useSyncExternalStore } from 'react';
import { isModalOpen } from '../../shared/ui/Dialog';
import { POPOVER_CLASS } from '../../shared/ui/popover';

export type ShortcutGroup = 'General' | 'Go to' | 'Ticket panel' | 'Board' | 'Inbox';

export const GROUP_ORDER: readonly ShortcutGroup[] = [
  'General',
  'Go to',
  'Ticket panel',
  'Board',
  'Inbox',
];

// The second key of a sequence has to follow within this time.
export const SEQUENCE_MS = 1000;

export interface ShortcutDef {
  // Lower-case keys, a space inside a sequence; empty for a key handled elsewhere
  keys: string;
  label: string;
  group: ShortcutGroup;
  run?: () => void;
  // key caps shown instead of the keys, for a hint
  shown?: readonly string[];
}

export interface Shortcut {
  id: number;
  label: string;
  group: ShortcutGroup;
  caps: readonly string[];
  sequence: boolean;
}

interface Entry extends Shortcut {
  keys: readonly string[];
  run: (() => void) | undefined;
}

const TEXT_FIELDS =
  'textarea, select, input:not([type="checkbox"], [type="radio"], [type="button"], [type="submit"], [type="reset"], [type="file"], [type="range"], [type="color"]), [contenteditable]:not([contenteditable="false"])';
const POPUPS =
  '[role="listbox"], [role="menu"], [role="combobox"], [role="option"], [role="menuitem"]';
// A popover surface takes its own keys, also on its buttons.
const POPOVER = `.${POPOVER_CLASS}`;
const ACTIVATES = 'a[href], button, summary, [role="button"], [role="link"]';

function blocked(target: EventTarget | null, key: string): boolean {
  if (!(target instanceof Element)) return false;
  if (target.closest(TEXT_FIELDS) || target.closest(POPUPS) || target.closest(POPOVER)) return true;
  // Enter already acts on a focused link or button
  return key === 'enter' && target.closest(ACTIVATES) !== null;
}

function nameOf(key: string): string | null {
  if (key.length === 1) return key.toLowerCase();
  return key === 'Enter' ? 'enter' : null;
}

function capOf(key: string): string {
  return key === 'enter' ? 'Enter' : key.toUpperCase();
}

// Single keys and two-key sequences; the latest registration of a key wins.
export class ShortcutRegistry {
  private entries: Entry[] = [];
  private listeners = new Set<() => void>();
  private snapshot: readonly Shortcut[] = [];
  private pending: { key: string; at: number } | null = null;
  private nextId = 0;

  register(def: ShortcutDef): () => void {
    const keys = def.keys === '' ? [] : def.keys.split(' ');
    const entry: Entry = {
      id: this.nextId++,
      keys,
      run: def.run,
      label: def.label,
      group: def.group,
      caps: def.shown ?? keys.map(capOf),
      sequence: keys.length === 2,
    };
    this.entries = [...this.entries, entry];
    this.publish();
    return () => {
      this.entries = this.entries.filter((other) => other !== entry);
      this.publish();
    };
  }

  subscribe = (listener: () => void): (() => void) => {
    this.listeners.add(listener);
    return () => {
      this.listeners.delete(listener);
    };
  };

  getSnapshot = (): readonly Shortcut[] => this.snapshot;

  private publish() {
    this.snapshot = this.entries.map(({ id, label, group, caps, sequence }) => ({
      id,
      label,
      group,
      caps,
      sequence,
    }));
    for (const listener of this.listeners) listener();
  }

  handle(event: KeyboardEvent): void {
    if (event.defaultPrevented || event.ctrlKey || event.metaKey || event.altKey) return;
    if (event.isComposing) return;
    const key = nameOf(event.key);
    if (key === null || blocked(event.target, key) || isModalOpen()) return;
    const now = Date.now();
    const first = this.pending && now - this.pending.at <= SEQUENCE_MS ? this.pending.key : null;
    this.pending = null;
    const latest = [...this.entries].reverse().filter((entry) => entry.run !== undefined);
    const sequenceHit =
      first === null
        ? undefined
        : latest.find((entry) => entry.keys[0] === first && entry.keys[1] === key);
    const found =
      sequenceHit ?? latest.find((entry) => entry.keys.length === 1 && entry.keys[0] === key);
    if (found) {
      event.preventDefault();
      found.run?.();
      return;
    }
    if (latest.some((entry) => entry.keys.length === 2 && entry.keys[0] === key)) {
      this.pending = { key, at: now };
    }
  }
}

export const shortcuts = new ShortcutRegistry();

// Registers a shortcut while the component is mounted and enabled.
export function useShortcut(def: ShortcutDef & { enabled?: boolean }): void {
  const { keys, label, group, shown, enabled = true } = def;
  const run = useRef(def.run);
  useEffect(() => {
    run.current = def.run;
  });
  const hint = shown?.join(' ');
  const runs = def.run !== undefined;
  useEffect(() => {
    if (!enabled) return;
    return shortcuts.register({
      keys,
      label,
      group,
      ...(hint === undefined ? {} : { shown: hint.split(' ') }),
      ...(runs ? { run: () => run.current?.() } : {}),
    });
  }, [keys, label, group, hint, enabled, runs]);
}

export function useShortcutList(): readonly Shortcut[] {
  return useSyncExternalStore(shortcuts.subscribe, shortcuts.getSnapshot);
}

// One listener for the page; mount it once.
export function useShortcutListener(): void {
  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      shortcuts.handle(event);
    };
    window.addEventListener('keydown', onKey);
    return () => {
      window.removeEventListener('keydown', onKey);
    };
  }, []);
}
