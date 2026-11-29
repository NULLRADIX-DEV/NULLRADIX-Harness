import { createContext, useContext, useEffect, useId } from 'react';

export interface UnsavedApi {
  // every reporter with unsent edits counts once
  report: (reporter: string, dirty: boolean) => void;
  // asks before `leave` runs; outside of the settings page it runs at once
  ask: (message: string, leave: () => void) => void;
}

export const UnsavedContext = createContext<UnsavedApi>({
  report: () => undefined,
  ask: (_message, leave) => {
    leave();
  },
});

export function useUnsavedChanges(dirty: boolean): void {
  const reporter = useId();
  const { report } = useContext(UnsavedContext);
  useEffect(() => {
    report(reporter, dirty);
    return () => {
      report(reporter, false);
    };
  }, [reporter, dirty, report]);
}

// For a change inside a section dropping unsent edits: `ask` first when there are some.
export function useAskBeforeLeaving(): UnsavedApi['ask'] {
  return useContext(UnsavedContext).ask;
}
