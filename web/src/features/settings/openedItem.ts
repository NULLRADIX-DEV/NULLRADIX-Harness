import { useState } from 'react';

// The item as its edit dialog opened it; after a refused save the newest one counts.
export function useOpenedItem<T>(latest: T): [item: T, refused: () => void] {
  const [opened] = useState(latest);
  const [wasRefused, setWasRefused] = useState(false);
  return [
    wasRefused ? latest : opened,
    () => {
      setWasRefused(true);
    },
  ];
}
