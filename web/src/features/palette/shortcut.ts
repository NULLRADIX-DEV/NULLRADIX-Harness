import { createContext, useEffect } from 'react';
import { useShortcut } from './shortcuts';

// The layout provides the opener; outside of it the search button does nothing.
export const OpenPaletteContext = createContext<() => void>(() => undefined);

// Apple systems take Cmd; their Ctrl+K deletes to the end of the line in a text field.
export function usesCommandKey(): boolean {
  return /Mac|iPhone|iPad/.test(navigator.userAgent);
}

export function shortcutLabel(command = usesCommandKey()): string {
  return command ? 'Cmd K' : 'Ctrl K';
}

export function shortcutKeys(command = usesCommandKey()): string {
  return command ? 'Meta+K' : 'Control+K';
}

// Cmd+K on Apple systems, Ctrl+K elsewhere; a field handling the keys itself keeps them.
export function isPaletteShortcut(event: KeyboardEvent, command = usesCommandKey()): boolean {
  const modifier = command ? event.metaKey && !event.ctrlKey : event.ctrlKey && !event.metaKey;
  return (
    !event.defaultPrevented &&
    modifier &&
    !event.altKey &&
    !event.shiftKey &&
    event.key.toLowerCase() === 'k'
  );
}

// Opens the palette from every page of the app.
export function usePaletteShortcut(open: () => void): void {
  useShortcut({ keys: '/', label: 'Search and commands', group: 'General', run: open });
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
