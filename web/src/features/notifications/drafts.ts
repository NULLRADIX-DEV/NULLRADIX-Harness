import { useState } from 'react';

// A text kept while it is edited; a saved value arriving, or a refused one put back, replaces it.
export function useDraft(value: string) {
  const [draft, setDraft] = useState(value);
  const [shown, setShown] = useState(value);
  if (value !== shown) {
    setShown(value);
    setDraft(value);
  }
  return [draft, setDraft] as const;
}
