import { queryOptions, useMutation, useQuery } from '@tanstack/react-query';
import { api, type components } from '../../shared/api/client';
import { ApiProblemError, unwrap } from '../../shared/api/errors';
import type { ChangeRegistry } from '../../shared/live/registry';
import { useInvalidate } from '../../shared/query/useInvalidate';
import { boardKeys } from '../boards/queries';
import { ticketKeys } from '../tickets/queries';

export type Estimate = components['schemas']['EstimateDto'];
export type CardEstimate = components['schemas']['CardEstimateDto'];
export type EstimateState = components['schemas']['EstimateStateDto'];
export type EstimateLevel = components['schemas']['EstimateLevelDto'];
export type EstimateMode = components['schemas']['EstimateModeDto'];

export type ConfirmInput = Omit<components['schemas']['ConfirmEstimate'], 'version'>;
export type SplitInput = components['schemas']['TicketDraftInput'];

export const estimateKeys = {
  all: ['estimates'] as const,
  one: (ticketKey: string) => [...estimateKeys.all, ticketKey] as const,
};

// Every write of an estimate is a change of its ticket.
export const estimatesLive: ChangeRegistry = {
  ticket: [estimateKeys.all],
};

// A ticket without an estimate answers 404; the section shows that as none.
function estimateQuery(ticketKey: string) {
  return queryOptions({
    queryKey: estimateKeys.one(ticketKey),
    queryFn: async (): Promise<Estimate | null> => {
      try {
        return unwrap(
          await api.GET('/api/v1/tickets/{ticketKey}/estimate', {
            params: { path: { ticketKey } },
          }),
        );
      } catch (error) {
        if (error instanceof ApiProblemError && error.code === 'estimate-not-found') return null;
        throw error;
      }
    },
  });
}

export function useEstimate(ticketKey: string) {
  return useQuery(estimateQuery(ticketKey));
}

// The estimate and the lists of cards show an estimate write.
function useEstimateChanged() {
  const estimates = useInvalidate(estimateKeys.all);
  const tickets = useInvalidate(ticketKeys.all);
  const boards = useInvalidate(boardKeys.all);
  return async () => {
    await Promise.all([estimates(), tickets(), boards()]);
  };
}

export function useStartEstimate() {
  const changed = useEstimateChanged();
  return useMutation({
    mutationFn: async (ticketKey: string) =>
      unwrap(
        await api.POST('/api/v1/tickets/{ticketKey}/estimate-runs', {
          params: { path: { ticketKey } },
        }),
      ),
    onSettled: changed,
  });
}

interface ConfirmVars {
  ticketKey: string;
  version: number;
  change: ConfirmInput;
}

export function useConfirmEstimate() {
  const changed = useEstimateChanged();
  return useMutation({
    mutationFn: async ({ ticketKey, version, change }: ConfirmVars) =>
      unwrap(
        await api.POST('/api/v1/tickets/{ticketKey}/estimate/confirm', {
          params: { path: { ticketKey } },
          body: { ...change, version },
        }),
      ),
    onSettled: changed,
  });
}

interface SplitVars {
  ticketKey: string;
  version: number;
  drafts: SplitInput[];
}

export function useSplitEstimate() {
  const changed = useEstimateChanged();
  return useMutation({
    mutationFn: async ({ ticketKey, version, drafts }: SplitVars) =>
      unwrap(
        await api.POST('/api/v1/tickets/{ticketKey}/estimate/split', {
          params: { path: { ticketKey } },
          body: { version, drafts },
        }),
      ).items,
    onSettled: changed,
  });
}
