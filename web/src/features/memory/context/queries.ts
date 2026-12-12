import { queryOptions, useMutation } from '@tanstack/react-query';
import { api, type components } from '../../../shared/api/client';
import { unwrap } from '../../../shared/api/errors';
import { useInvalidate } from '../../../shared/query/useInvalidate';
import { memoryKeys } from '../queries';

export type ContextPreview = components['schemas']['ContextPreviewDto'];
export type ContextText = components['schemas']['ContextTextDto'];
export type ContextBudget = components['schemas']['ContextBudgetDto'];
export type ContextPart = components['schemas']['ContextPartDto'];

// Under the memory prefix, so a change of any entry builds the preview again.
export const contextKeys = {
  one: (project: string) => [...memoryKeys.all, 'context', project] as const,
};

export function contextQuery(project: string) {
  return queryOptions({
    queryKey: contextKeys.one(project),
    queryFn: async () =>
      unwrap(
        await api.GET('/api/v1/memory/context/{project}', {
          params: { path: { project } },
        }),
      ),
  });
}

export interface BudgetVars {
  // none goes back to the default
  budget: number | null;
}

export function useSetBudget(project: string) {
  const changed = useInvalidate(memoryKeys.all);
  return useMutation({
    mutationFn: async ({ budget }: BudgetVars) =>
      unwrap(
        await api.PUT('/api/v1/memory/context/{project}/budget', {
          params: { path: { project } },
          body: { budget },
        }),
      ),
    onSettled: changed,
  });
}
