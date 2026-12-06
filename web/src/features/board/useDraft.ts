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
  // The draft went out as the saved value that `saved` recognises; text typed since stays.
  keep: (saved: (text: string) => boolean) => void;
}

interface DraftState {
  // the saved value the draft shows
  base: string;
  // the saved value the typing started from
  from: string;
  draft: string;
  // set once a kept draft is saved: the saved value that fits becomes the new `from`
  kept: ((text: string) => boolean) | null;
}

// A new saved value replaces the draft unless the user typed something else.
export function useDraft(value: string, normalize: (text: string) => string = same): Draft {
  const [state, setState] = useState<DraftState>({
    base: value,
    from: value,
    draft: value,
    kept: null,
  });
  let current = state;
  if (state.base !== value) {
    const typed = state.draft !== state.base && normalize(state.draft) !== normalize(value);
    current = typed
      ? {
          ...state,
          base: value,
          ...(state.kept?.(value) ? { from: value, kept: null } : {}),
        }
      : { base: value, from: value, draft: value, kept: null };
    setState(current);
  }
  const setDraft = useCallback((draft: string) => {
    setState((previous) => ({ ...previous, draft }));
  }, []);
  const reset = useCallback(() => {
    setState({ base: value, from: value, draft: value, kept: null });
  }, [value]);
  // The kept draft may be saved here already or only a moment later.
  const keep = (saved: (text: string) => boolean) => {
    setState((previous) =>
      saved(previous.base)
        ? { ...previous, from: previous.base, kept: null }
        : { ...previous, kept: saved },
    );
  };
  const dirty = normalize(current.draft) !== normalize(current.base);
  return {
    draft: current.draft,
    setDraft,
    behind: dirty && normalize(current.base) !== normalize(current.from),
    reset,
    keep,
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
