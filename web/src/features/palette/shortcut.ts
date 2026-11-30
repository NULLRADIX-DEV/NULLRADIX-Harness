import { createContext, useEffect } from 'react';

// The layout provides the opener; outside of it the search button does nothing.
export const OpenPaletteContext = createContext<() => void>(() => undefined);

// Ctrl+K or Cmd+K; a field that already handled the keys keeps them.
export function isPaletteShortcut(event: KeyboardEvent): boolean {
  return (
    !event.defaultPrevented &&
    (event.ctrlKey || event.metaKey) &&
    !event.altKey &&
    !event.shiftKey &&
    event.key.toLowerCase() === 'k'
  );
}

// Opens the palette from every page of the app.
export function usePaletteShortcut(open: () => void): void {
  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (!isPaletteShortcut(event)) return;
      event.preventDefault();
      open();
    };
    window.addEventListener('keydown', onKey);
    return () => {
      window.removeEventListener('keydown', onKey);
    };
  }, [open]);
}
