import { createContext, useContext, useEffect } from 'react';

// A section with unsaved edits reports them; the page asks before it swaps sections.
export const UnsavedContext = createContext<(dirty: boolean) => void>(() => undefined);

export function useUnsavedChanges(dirty: boolean): void {
  const report = useContext(UnsavedContext);
  useEffect(() => {
    report(dirty);
    return () => {
      report(false);
    };
  }, [dirty, report]);
}
