import { useCallback, useMemo } from 'react';
import { useSearchParams } from 'react-router';

export type CodeTab = 'map' | 'modules' | 'search' | 'outline';
export const CODE_TABS: readonly CodeTab[] = ['map', 'modules', 'search', 'outline'];

// Where the code view stands; all of it lives in the address.
export interface CodeRoute {
  // name of the repository, empty for the first one
  repository: string;
  tab: CodeTab;
  // the text of the search
  query: string;
  // the file, folder or symbol the outline shows
  path: string;
  // the symbol whose references are shown, as `path:line`
  symbol: string;
  // id of the symbol to take when `symbol` names several, empty for none
  pick: string;
}

export interface CodeRouteControl extends CodeRoute {
  set: (change: Partial<CodeRoute>) => void;
}

function isTab(value: string | null): value is CodeTab {
  return CODE_TABS.some((tab) => tab === value);
}

// ids are positive and stay within what a number holds exactly
const ID = /^[1-9][0-9]{0,14}$/;

export function readCodeRoute(params: URLSearchParams): CodeRoute {
  const tab = params.get('ct');
  return {
    repository: params.get('repo') ?? '',
    tab: isTab(tab) ? tab : 'map',
    query: params.get('cq') ?? '',
    path: params.get('cp') ?? '',
    symbol: params.get('cs') ?? '',
    pick: ID.test(params.get('ci') ?? '') ? (params.get('ci') ?? '') : '',
  };
}

const NAMES: Readonly<Record<keyof CodeRoute, string>> = {
  repository: 'repo',
  tab: 'ct',
  query: 'cq',
  path: 'cp',
  symbol: 'cs',
  pick: 'ci',
};

export function writeCodeRoute(
  params: URLSearchParams,
  change: Partial<CodeRoute>,
): URLSearchParams {
  const next = new URLSearchParams(params);
  // a pick belongs to the symbol it was made for
  const full = 'symbol' in change && !('pick' in change) ? { ...change, pick: '' } : change;
  for (const [field, value] of Object.entries(full)) {
    const name = NAMES[field as keyof CodeRoute];
    // the first tab is the one an address without a tab shows
    if (value === '' || (field === 'tab' && value === 'map')) next.delete(name);
    else next.set(name, value);
  }
  return next;
}

export function useCodeRoute(): CodeRouteControl {
  const [params, setParams] = useSearchParams();
  const route = useMemo(() => readCodeRoute(params), [params]);
  const set = useCallback(
    (change: Partial<CodeRoute>) => {
      // choosing a folder or a symbol is a step the back button undoes; typing and tabs are not
      const step = 'path' in change || 'symbol' in change;
      setParams((prev) => writeCodeRoute(prev, change), { replace: !step });
    },
    [setParams],
  );
  return { ...route, set };
}
