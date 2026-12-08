import { queryOptions } from '@tanstack/react-query';
import { api, type components } from '../../shared/api/client';
import { unwrap } from '../../shared/api/errors';
import type { ChangeRegistry } from '../../shared/live/registry';

export type CostReport = components['schemas']['CostReportDto'];
export type CostGroup = components['schemas']['CostGroupDto'];
export type CostTotals = components['schemas']['CostTotalsDto'];
export type CostGroupBy = components['schemas']['CostGroupByDto'];

// What one report asks for; a missing day range is the whole history of a ticket.
export interface CostsParams {
  from?: string;
  to?: string;
  groupBy: CostGroupBy;
  ticketKey: string | null;
}

export const costKeys = {
  all: ['costs'] as const,
  report: (params: CostsParams) => [...costKeys.all, 'report', params] as const,
};

// Costs sum the settled runs; accounts and projects name the groups, budgets bound them.
export const costsLive: ChangeRegistry = {
  run: [costKeys.all],
  account: [costKeys.all],
  project: [costKeys.all],
  budget: [costKeys.all],
};

export function costsQuery(params: CostsParams) {
  return queryOptions({
    queryKey: costKeys.report(params),
    queryFn: async () =>
      unwrap(
        await api.GET('/api/v1/costs', {
          params: {
            query: {
              ...(params.from === undefined ? {} : { from: params.from }),
              ...(params.to === undefined ? {} : { to: params.to }),
              groupBy: params.groupBy,
              ...(params.ticketKey === null ? {} : { ticketKey: params.ticketKey }),
            },
          },
        }),
      ),
  });
}
