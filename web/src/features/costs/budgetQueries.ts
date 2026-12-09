import { queryOptions, useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { useEffect } from 'react';
import { api, type components } from '../../shared/api/client';
import { unwrap, unwrapEmpty } from '../../shared/api/errors';
import type { ChangeRegistry } from '../../shared/live/registry';
import { useInvalidate } from '../../shared/query/useInvalidate';
import { dispatcherKeys } from '../dispatcher/queries';

export type Budget = components['schemas']['BudgetDto'];
export type BudgetScope = components['schemas']['BudgetScopeDto'];
export type BudgetPeriod = components['schemas']['BudgetPeriodDto'];
export type BudgetState = components['schemas']['BudgetStateDto'];
export type CreateBudgetInput = components['schemas']['CreateBudget'];
export type UpdateBudgetInput = components['schemas']['UpdateBudget'] & { id: string };

export const budgetKeys = {
  all: ['budgets'] as const,
  list: () => [...budgetKeys.all, 'list'] as const,
};

// A budget's standing sums settled runs and names a project or an account.
export const budgetsLive: ChangeRegistry = {
  budget: [budgetKeys.all],
  run: [budgetKeys.all],
  account: [budgetKeys.all],
  project: [budgetKeys.all],
};

export function budgetsQuery() {
  return queryOptions({
    queryKey: budgetKeys.list(),
    queryFn: async () => unwrap(await api.GET('/api/v1/budgets')).items,
  });
}

// A new period applies the budgets again: ask for the list and the dispatcher state then.
const EDGE_MARGIN_MS = 1000;
const STALE_RETRY_MS = 10_000;
const MAX_TIMER_MS = 2_147_483_647;

// The first period end of the list; one already behind means the list is stale.
function firstPeriodEnd(budgets: readonly Budget[] | undefined): number | null {
  const ends = (budgets ?? []).map((budget) => budget.standing.periodEndsAt);
  return ends.length > 0 ? Math.min(...ends) : null;
}

function edgeDelay(end: number, now: number): number {
  return end > now ? Math.min(end - now + EDGE_MARGIN_MS, MAX_TIMER_MS) : STALE_RETRY_MS;
}

// The budgets with their standing, asked again when a period ends.
export function useBudgets() {
  const query = useQuery(budgetsQuery());
  const queryClient = useQueryClient();
  const data = query.data;
  const updatedAt = query.dataUpdatedAt;
  useEffect(() => {
    const end = firstPeriodEnd(data);
    if (end === null) return undefined;
    const timer = setTimeout(
      () => {
        void queryClient.invalidateQueries({ queryKey: budgetKeys.all });
        void queryClient.invalidateQueries({ queryKey: dispatcherKeys.status() });
      },
      edgeDelay(end, Date.now()),
    );
    return () => {
      clearTimeout(timer);
    };
  }, [queryClient, data, updatedAt]);
  return query;
}

export function useCreateBudget() {
  const invalidate = useInvalidate(budgetKeys.all);
  return useMutation({
    mutationFn: async (input: CreateBudgetInput) =>
      unwrap(await api.POST('/api/v1/budgets', { body: input })),
    onSettled: invalidate,
  });
}

export function useUpdateBudget() {
  const invalidate = useInvalidate(budgetKeys.all);
  return useMutation({
    mutationFn: async ({ id, ...body }: UpdateBudgetInput) =>
      unwrap(
        await api.PATCH('/api/v1/budgets/{budgetId}', {
          params: { path: { budgetId: id } },
          body,
        }),
      ),
    onSettled: invalidate,
  });
}

export function useDeleteBudget() {
  const invalidate = useInvalidate(budgetKeys.all);
  return useMutation({
    mutationFn: async ({ id, version }: { id: string; version: number }) => {
      unwrapEmpty(
        await api.DELETE('/api/v1/budgets/{budgetId}', {
          params: { path: { budgetId: id }, query: { version } },
        }),
      );
    },
    onSettled: invalidate,
  });
}

export function useReleaseBudget() {
  const invalidate = useInvalidate(budgetKeys.all);
  const invalidateStatus = useInvalidate(dispatcherKeys.status());
  return useMutation({
    mutationFn: async ({ id, version }: { id: string; version: number }) =>
      unwrap(
        await api.POST('/api/v1/budgets/{budgetId}/release', {
          params: { path: { budgetId: id } },
          body: { version },
        }),
      ),
    onSettled: async () => {
      await Promise.all([invalidate(), invalidateStatus()]);
    },
  });
}
