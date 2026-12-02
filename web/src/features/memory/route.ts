import { useCallback, useMemo } from 'react';
import { useSearchParams } from 'react-router';
import { ENTRY_PARAM, readFilter, writeFilter, type MemoryFilter } from './filter';

export interface MemoryRoute {
  filter: MemoryFilter;
  setFilter: (filter: MemoryFilter) => void;
  // the open entry; every view, such as the list, opens one through `openEntry`
  entryId: string | null;
  // a filter given with it is set in the same step
  openEntry: (id: string | null, filter?: MemoryFilter) => void;
}

// Filter and open entry live in the address, so a link or another view can set them.
export function useMemoryRoute(): MemoryRoute {
  const [params, setParams] = useSearchParams();
  const filter = useMemo(() => readFilter(params), [params]);
  const entryId = params.get(ENTRY_PARAM);
  const setFilter = useCallback(
    (next: MemoryFilter) => {
      setParams((prev) => writeFilter(prev, next), { replace: true });
    },
    [setParams],
  );
  const openEntry = useCallback(
    (id: string | null, withFilter?: MemoryFilter) => {
      setParams((prev) => {
        const next =
          withFilter === undefined ? new URLSearchParams(prev) : writeFilter(prev, withFilter);
        if (id === null) next.delete(ENTRY_PARAM);
        else next.set(ENTRY_PARAM, id);
        return next;
      });
    },
    [setParams],
  );
  return { filter, setFilter, entryId, openEntry };
}
