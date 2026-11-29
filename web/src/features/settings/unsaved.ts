import { createContext, useContext, useEffect, useId } from 'react';

// Every reporter with unsent edits counts once; the page asks before it swaps or leaves.
export const UnsavedContext = createContext<(reporter: string, dirty: boolean) => void>(
  () => undefined,
);

export function useUnsavedChanges(dirty: boolean): void {
  const reporter = useId();
  const report = useContext(UnsavedContext);
  useEffect(() => {
    report(reporter, dirty);
    return () => {
      report(reporter, false);
    };
  }, [reporter, dirty, report]);
}
