import { useQuery } from '@tanstack/react-query';
import { useMemo } from 'react';
import { dispatcherConfigQuery } from '../dispatcher/queries';
import type { AutoLabels } from '../tickets/autoLabel';

// The opt-in and opt-out label of the dispatcher; null until the configuration is read.
export function useAutoLabels(): AutoLabels | null {
  const config = useQuery(dispatcherConfigQuery()).data?.config;
  const optInLabel = config?.optInLabel ?? null;
  const optOutLabel = config?.optOutLabel ?? null;
  const loaded = config !== undefined;
  return useMemo(
    () => (loaded ? { optInLabel, optOutLabel } : null),
    [loaded, optInLabel, optOutLabel],
  );
}
