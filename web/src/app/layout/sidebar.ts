import { createContext, useEffect } from 'react';

export const SIDEBAR_STORAGE_KEY = 'nullradix-sidebar';

// True while the built-in sidebar shows icons only; theme shells never provide it.
export const SidebarCollapsedContext = createContext(false);

function typing(target: EventTarget | null): boolean {
  return (
    target instanceof HTMLElement &&
    (target.isContentEditable || target.matches('input, textarea, select'))
  );
}

// Ctrl+B or Cmd+B outside of text fields; a key another handler took stays with it.
export function isSidebarShortcut(event: KeyboardEvent): boolean {
  return (
    !event.defaultPrevented &&
    (event.ctrlKey || event.metaKey) &&
    !event.altKey &&
    !event.shiftKey &&
    event.key.toLowerCase() === 'b' &&
    !typing(event.target)
  );
}

export function useSidebarShortcut(toggle: () => void): void {
  useEffect(() => {
    function onKey(event: KeyboardEvent) {
      if (!isSidebarShortcut(event)) return;
      event.preventDefault();
      toggle();
    }
    window.addEventListener('keydown', onKey);
    return () => {
      window.removeEventListener('keydown', onKey);
    };
  }, [toggle]);
}
