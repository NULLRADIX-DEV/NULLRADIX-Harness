import { useEffect, useEffectEvent, useState } from 'react';

export const TYPING_DEBOUNCE_MS = 200;

// A typed value goes to the address after a pause; a value changed from outside replaces it.
export function useTyped(
  value: string,
  commit: (next: string) => void,
): [string, (next: string) => void] {
  const [text, setText] = useState(value);
  const [sent, setSent] = useState(value);
  const [seen, setSeen] = useState(value);
  if (value !== seen) {
    setSeen(value);
    if (value !== sent) {
      setSent(value);
      setText(value);
    }
  }
  const send = useEffectEvent((next: string) => {
    setSent(next);
    commit(next);
  });
  useEffect(() => {
    if (text === sent) return undefined;
    const timer = window.setTimeout(() => {
      send(text);
    }, TYPING_DEBOUNCE_MS);
    return () => {
      window.clearTimeout(timer);
    };
  }, [text, sent]);
  return [text, setText];
}
