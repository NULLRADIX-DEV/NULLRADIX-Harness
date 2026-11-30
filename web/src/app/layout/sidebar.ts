import { createContext, useCallback, useEffect, useState, useSyncExternalStore } from 'react';

export const SIDEBAR_STORAGE_KEY = 'nullradix-sidebar';
// laptop widths: wider than the top bar, narrower than a large monitor; the sidebar starts as icons
export const LAPTOP_QUERY = '(min-width: 901px) and (max-width: 1600px)';
// the sidebar is a bar on top here and never collapses
export const NARROW_QUERY = '(max-width: 900px)';

type Choice = 'collapsed' | 'expanded';

// True while the built-in sidebar shows icons only; theme shells never provide it.
export const SidebarCollapsedContext = createContext(false);

function useMedia(query: string): boolean {
  const subscribe = useCallback(
    (onChange: () => void) => {
      const list = window.matchMedia(query);
      list.addEventListener('change', onChange);
      return () => {
        list.removeEventListener('change', onChange);
      };
    },
    [query],
  );
  return useSyncExternalStore(
    subscribe,
    () => window.matchMedia(query).matches,
    () => false,
  );
}

function readChoice(): Choice | null {
  try {
    const value = window.localStorage.getItem(SIDEBAR_STORAGE_KEY);
    return value === 'collapsed' || value === 'expanded' ? value : null;
  } catch {
    return null;
  }
}

function writeChoice(choice: Choice | null): void {
  try {
    if (choice === null) window.localStorage.removeItem(SIDEBAR_STORAGE_KEY);
    else window.localStorage.setItem(SIDEBAR_STORAGE_KEY, choice);
  } catch {
    // nothing to keep it in: the choice lasts for this visit
  }
}

export interface SidebarState {
  collapsed: boolean;
  // false on narrow windows: nothing to collapse there
  canCollapse: boolean;
  toggle: () => void;
}

// Collapsed by hand or by the window width; a choice equal to what the width gives is dropped again.
export function useSidebarCollapse(): SidebarState {
  const laptop = useMedia(LAPTOP_QUERY);
  const narrow = useMedia(NARROW_QUERY);
  const [choice, setChoice] = useState<Choice | null>(readChoice);
  const chosen = choice === null ? laptop : choice === 'collapsed';
  const toggle = useCallback(() => {
    const next: Choice = chosen ? 'expanded' : 'collapsed';
    const kept = next === (laptop ? 'collapsed' : 'expanded') ? null : next;
    writeChoice(kept);
    setChoice(kept);
  }, [chosen, laptop]);
  return { collapsed: chosen && !narrow, canCollapse: !narrow, toggle };
}

// Inputs that take typed text; Ctrl+B there may mean something to the field.
const TEXT_FIELDS =
  'textarea, select, input:not([type="checkbox"], [type="radio"], [type="button"], [type="submit"], [type="reset"], [type="file"], [type="range"], [type="color"])';

function typing(target: EventTarget | null): boolean {
  return target instanceof HTMLElement && (target.isContentEditable || target.matches(TEXT_FIELDS));
}

// Ctrl+B or Cmd+B outside of text fields, once per press; a key another handler took stays with it.
export function isSidebarShortcut(event: KeyboardEvent): boolean {
  return (
    !event.defaultPrevented &&
    !event.repeat &&
    (event.ctrlKey || event.metaKey) &&
    !event.altKey &&
    !event.shiftKey &&
    event.key.toLowerCase() === 'b' &&
    !typing(event.target)
  );
}

export function shortcutText(userAgent: string): string {
  return /Mac|iPhone|iPad/.test(userAgent) ? 'Cmd+B' : 'Ctrl+B';
}

export function useSidebarShortcut(toggle: () => void, enabled: boolean): void {
  useEffect(() => {
    if (!enabled) return;
    function onKey(event: KeyboardEvent) {
      if (!isSidebarShortcut(event)) return;
      event.preventDefault();
      toggle();
    }
    window.addEventListener('keydown', onKey);
    return () => {
      window.removeEventListener('keydown', onKey);
    };
  }, [toggle, enabled]);
}
