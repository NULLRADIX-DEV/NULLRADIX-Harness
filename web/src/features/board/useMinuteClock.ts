import { useEffect, useState } from 'react';

const MINUTE_MS = 60_000;

// The time in milliseconds, renewed every minute; the day sections change no faster.
export function useMinuteClock(): number {
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    const timer = setInterval(() => {
      setNow(Date.now());
    }, MINUTE_MS);
    return () => {
      clearInterval(timer);
    };
  }, []);
  return now;
}
