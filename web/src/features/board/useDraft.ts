import { createContext, useCallback, useContext, useEffect, useId, useState } from 'react';
import type { Resolved } from './conflict';

// Inline fields save on blur. They are tracked separately from drafts that need an explicit save.
export const InlineDraftContext = createContext<(reporter: string, dirty: boolean) => void>(
  () => undefined,
);

export function useInlineDirty(dirty: boolean): void {
  const reporter = useId();
  const report = useContext(InlineDraftContext);
  useEffect(() => {
    report(reporter, dirty);
    return () => {
      report(reporter, false);
    };
  }, [report, reporter, dirty]);
}

function same(text: string): string {
  return text;
}

export interface Draft {
  draft: string;
  setDraft: (draft: string) => void;
  // The user typed and the saved value changed since typing started.
  behind: boolean;
  // Drops the draft and shows the saved value.
  reset: () => void;
}

// A new saved value replaces the draft unless the user typed something else.
export function useDraft(value: string, normalize: (text: string) => string = same): Draft {
  const [state, setState] = useState({ base: value, from: value, draft: value });
  let current = state;
  if (state.base !== value) {
    const typed = state.draft !== state.base && normalize(state.draft) !== normalize(value);
    current = typed ? { ...state, base: value } : { base: value, from: value, draft: value };
    setState(current);
  }
  const setDraft = useCallback((draft: string) => {
    setState((previous) => ({ ...previous, draft }));
  }, []);
  const reset = useCallback(() => {
    setState({ base: value, from: value, draft: value });
  }, [value]);
  const dirty = normalize(current.draft) !== normalize(current.base);
  return {
    draft: current.draft,
    setDraft,
    behind: dirty && normalize(current.base) !== normalize(current.from),
    reset,
  };
}

// Calls `apply` once for each conflict the person settled on one of `fields`.
export function useResolved(
  resolved: Resolved,
  fields: readonly string[],
  apply: (outcome: Resolved['outcome'], kept: Resolved['kept']) => void,
): void {
  const [seen, setSeen] = useState(resolved.epoch);
  if (seen === resolved.epoch) return;
  setSeen(resolved.epoch);
  if (fields.some((field) => resolved.fields.includes(field)))
    apply(resolved.outcome, resolved.kept);
}
