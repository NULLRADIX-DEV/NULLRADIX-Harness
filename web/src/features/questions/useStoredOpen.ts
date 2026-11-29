import { useState } from 'react';

function read(key: string): boolean {
  try {
    return window.localStorage.getItem(key) !== '0';
  } catch {
    return true;
  }
}

// Open unless this browser stored it closed; blocked storage keeps the choice for the visit only.
export function useStoredOpen(key: string): [boolean, () => void] {
  const [open, setOpen] = useState(() => read(key));
  function toggle() {
    const next = !open;
    setOpen(next);
    try {
      window.localStorage.setItem(key, next ? '1' : '0');
    } catch {
      // nothing to keep it in
    }
  }
  return [open, toggle];
}
