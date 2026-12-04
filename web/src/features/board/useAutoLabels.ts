import { useQuery, useQueryClient } from '@tanstack/react-query';
import { useMemo } from 'react';
import { dispatcherConfigQuery } from '../dispatcher/queries';
import type { AutoLabels } from '../tickets/autoLabel';

export const LABELS_UNREADABLE = 'Could not read the dispatcher labels, so nothing was created.';

// The opt-in and opt-out label of the dispatcher; opt is null until the configuration is read.
export function useAutoLabelsState(): { opt: AutoLabels | null; failed: boolean } {
  const query = useQuery(dispatcherConfigQuery());
  const config = query.data?.config;
  const optInLabel = config?.optInLabel ?? null;
  const optOutLabel = config?.optOutLabel ?? null;
  const loaded = config !== undefined;
  const opt = useMemo(
    () => (loaded ? { optInLabel, optOutLabel } : null),
    [loaded, optInLabel, optOutLabel],
  );
  return { opt, failed: opt === null && query.isError };
}

export function useAutoLabels(): AutoLabels | null {
  return useAutoLabelsState().opt;
}

// The labels of the dispatcher: the cache while fresh, else fetched; throws if they cannot be read.
export function useReadAutoLabels(): () => Promise<AutoLabels> {
  const client = useQueryClient();
  return async () => {
    const { config } = await client.query(dispatcherConfigQuery());
    return { optInLabel: config.optInLabel ?? null, optOutLabel: config.optOutLabel ?? null };
  };
}
