import { useCallback, useMemo } from 'react';
import { useSearchParams } from 'react-router';
import { CODE_PARAMS } from '../memory/filter';

export type CodeTab = 'modules' | 'search' | 'outline';
export const CODE_TABS: readonly CodeTab[] = ['modules', 'search', 'outline'];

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
}

export interface CodeRouteControl extends CodeRoute {
  set: (change: Partial<CodeRoute>) => void;
}

function isTab(value: string | null): value is CodeTab {
  return CODE_TABS.some((tab) => tab === value);
}

export function readCodeRoute(params: URLSearchParams): CodeRoute {
  const tab = params.get('ct');
  return {
    repository: params.get('repo') ?? '',
    tab: isTab(tab) ? tab : 'modules',
    query: params.get('cq') ?? '',
    path: params.get('cp') ?? '',
    symbol: params.get('cs') ?? '',
  };
}

const NAMES: Readonly<Record<keyof CodeRoute, string>> = {
  repository: 'repo',
  tab: 'ct',
  query: 'cq',
  path: 'cp',
  symbol: 'cs',
};

export function writeCodeRoute(
  params: URLSearchParams,
  change: Partial<CodeRoute>,
): URLSearchParams {
  const next = new URLSearchParams(params);
  for (const [field, value] of Object.entries(change)) {
    const name = NAMES[field as keyof CodeRoute];
    // the first tab is the one an address without a tab shows
    if (value === '' || (field === 'tab' && value === 'modules')) next.delete(name);
    else next.set(name, value);
  }
  return next;
}

export function clearCodeRoute(params: URLSearchParams): URLSearchParams {
  const next = new URLSearchParams(params);
  for (const name of CODE_PARAMS) next.delete(name);
  return next;
}

export function useCodeRoute(): CodeRouteControl {
  const [params, setParams] = useSearchParams();
  const route = useMemo(() => readCodeRoute(params), [params]);
  const set = useCallback(
    (change: Partial<CodeRoute>) => {
      setParams((prev) => writeCodeRoute(prev, change), { replace: true });
    },
    [setParams],
  );
  return { ...route, set };
}
