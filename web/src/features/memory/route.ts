import { useCallback, useMemo } from 'react';
import { useSearchParams } from 'react-router';
import { writeCodeRoute } from '../codemap/route';
import { CODE_PARAMS, ENTRY_PARAM, readFilter, writeFilter, type MemoryFilter } from './filter';

export type MemoryView =
  'entries' | 'graph' | 'code' | 'context' | 'journal' | 'gaps' | 'duplicates' | 'upkeep';

export interface MemoryRoute {
  // entries as list or graph, gaps, duplicates, or the code map, context or journal
  view: MemoryView;
  setView: (view: MemoryView) => void;
  filter: MemoryFilter;
  setFilter: (filter: MemoryFilter) => void;
  // the open entry; every view, such as the list, opens one through `openEntry`
  entryId: string | null;
  // a filter given with it is set in the same step
  openEntry: (id: string | null, filter?: MemoryFilter) => void;
  // the code view of the project at a file, or at a symbol of a file
  openCode: (target: CodeTarget) => void;
}

export interface CodeTarget {
  repository: string;
  path: string;
  symbol: string | null;
}

// Filter and open entry live in the address, so a link or another view can set them.
export function useMemoryRoute(): MemoryRoute {
  const [params, setParams] = useSearchParams();
  const filter = useMemo(() => readFilter(params), [params]);
  const entryId = params.get(ENTRY_PARAM);
  const asked = params.get('view');
  // code, context and journal belong to a project, the graph and gaps to all; the rest to General
  const view: MemoryView =
    asked === 'graph' ||
    asked === 'gaps' ||
    ((asked === 'duplicates' || asked === 'upkeep') && filter.project === '')
      ? asked
      : filter.project !== '' && (asked === 'code' || asked === 'context' || asked === 'journal')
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
          const asked = next.get('view');
          if (
            withFilter.project === '' &&
            (asked === 'code' || asked === 'context' || asked === 'journal')
          ) {
            next.delete('view');
          }
        }
        if (id === null) next.delete(ENTRY_PARAM);
        else next.set(ENTRY_PARAM, id);
        return next;
      });
    },
    [setParams],
  );
  const openCode = useCallback(
    (target: CodeTarget) => {
      setParams((prev) => {
        const next = new URLSearchParams(prev);
        for (const name of [...CODE_PARAMS, 'ci', 'cv', ENTRY_PARAM]) next.delete(name);
        next.set('view', 'code');
        return writeCodeRoute(next, {
          repository: target.repository,
          tab: 'outline',
          path: target.path,
          symbol: target.symbol ?? '',
        });
      });
    },
    [setParams],
  );
  return { view, setView, filter, setFilter, entryId, openEntry, openCode };
}
