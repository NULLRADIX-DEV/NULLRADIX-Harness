import { createContext, useContext, useEffect } from 'react';

export interface SectionState {
  // the h2 of the shown section; names a panel without a heading
  headingId: string | undefined;
  // sub-page of the shown section, when it has some
  sub: string | undefined;
  // slot in the page header for the save state
  slot: HTMLElement | null;
  flagSubs: (ids: readonly string[]) => void;
  // shows another sub-page of the shown section
  openSub: (sub: string) => void;
}

export const SectionContext = createContext<SectionState>({
  headingId: undefined,
  sub: undefined,
  slot: null,
  flagSubs: () => undefined,
  openSub: () => undefined,
});

export function useSection(): SectionState {
  return useContext(SectionContext);
}

// Marks sub-pages in the navigation, for example those with a field error.
export function useFlaggedSubs(ids: readonly string[]): void {
  const { flagSubs } = useSection();
  const key = ids.join(' ');
  useEffect(() => {
    flagSubs(key === '' ? [] : key.split(' '));
    return () => {
      flagSubs([]);
    };
  }, [key, flagSubs]);
}

// Names a panel with no heading of its own after the h2 of its section.
export function useSectionLabel(
  fallback: string,
): { 'aria-labelledby': string } | { 'aria-label': string } {
  const { headingId } = useSection();
  return headingId ? { 'aria-labelledby': headingId } : { 'aria-label': fallback };
}
