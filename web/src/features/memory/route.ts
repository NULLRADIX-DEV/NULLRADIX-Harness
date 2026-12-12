import { useCallback, useMemo } from 'react';
import { useSearchParams } from 'react-router';
import { CODE_PARAMS, ENTRY_PARAM, readFilter, writeFilter, type MemoryFilter } from './filter';

export type MemoryView = 'entries' | 'graph' | 'code' | 'journal';

export interface MemoryRoute {
  // the entries of the area as a list or a graph, or the code map or journal of the project it is
  view: MemoryView;
  setView: (view: MemoryView) => void;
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
  const asked = params.get('view');
  // the code map and the journal belong to a project; the graph to every area
  const view: MemoryView =
    asked === 'graph'
      ? 'graph'
      : filter.project !== '' && (asked === 'code' || asked === 'journal')
        ? asked
        : 'entries';
  const setView = useCallback(
    (next: MemoryView) => {
      setParams(
        (prev) => {
          const params = new URLSearchParams(prev);
          for (const name of CODE_PARAMS) params.delete(name);
          params.delete(ENTRY_PARAM);
          if (next !== 'entries') params.set('view', next);
          return params;
        },
        { replace: true },
      );
    },
    [setParams],
  );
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
        // another project is another code map, and General has none
        if (withFilter !== undefined && withFilter.project !== readFilter(prev).project) {
          for (const name of CODE_PARAMS) if (name !== 'view') next.delete(name);
          if (withFilter.project === '' && ['code', 'journal'].includes(next.get('view') ?? ''))
            next.delete('view');
        }
        if (id === null) next.delete(ENTRY_PARAM);
        else next.set(ENTRY_PARAM, id);
        return next;
      });
    },
    [setParams],
  );
  return { view, setView, filter, setFilter, entryId, openEntry };
}
