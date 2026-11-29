import {
  infiniteQueryOptions,
  queryOptions,
  useMutation,
  useQueryClient,
} from '@tanstack/react-query';
import { api, type components } from '../../shared/api/client';
import { unwrap } from '../../shared/api/errors';
import { dispatcherKeys } from './queries';

export type LogLine = components['schemas']['LogLineDto'];
export type LogPage = components['schemas']['LogPageDto'];
export type Suggestion = components['schemas']['SuggestionDto'];
export type SuggestionList = components['schemas']['SuggestionListDto'];
export type PatchOp = components['schemas']['PatchOpDto'];
export type LogLevel = 'debug' | 'info' | 'warn' | 'error';

export const LOG_PAGE = 100;

export interface LogFilter {
  level: LogLevel;
  subject: string;
  runId: string | null;
}

export function logQuery(filter: LogFilter) {
  const subject = filter.subject.trim();
  return infiniteQueryOptions({
    queryKey: [...dispatcherKeys.log(), filter.level, subject, filter.runId] as const,
    initialPageParam: null as string | null,
    queryFn: async ({ pageParam }) =>
      unwrap(
        await api.GET('/api/v1/dispatcher/log', {
          params: {
            query: {
              level: filter.level,
              limit: LOG_PAGE,
              ...(pageParam !== null && { before: pageParam }),
              ...(subject !== '' && { subject }),
              ...(filter.runId !== null && { runId: filter.runId }),
            },
          },
        }),
      ),
    getNextPageParam: (page: LogPage) => page.next ?? null,
  });
}

export function suggestionsQuery() {
  return queryOptions({
    queryKey: dispatcherKeys.suggestions(),
    queryFn: async () => unwrap(await api.GET('/api/v1/dispatcher/suggestions')),
  });
}

// The answer holds the new list; the configuration changed too when one was applied.
function useListAnswer() {
  const queryClient = useQueryClient();
  return (list: SuggestionList) => {
    queryClient.setQueryData(dispatcherKeys.suggestions(), list);
  };
}

export function useApplySuggestion() {
  const queryClient = useQueryClient();
  const keep = useListAnswer();
  return useMutation({
    mutationFn: async (input: { id: string; configHash: string }) =>
      unwrap(
        await api.POST('/api/v1/dispatcher/suggestions/{id}/apply', {
          params: { path: { id: input.id } },
          body: { configHash: input.configHash },
        }),
      ),
    onSuccess: (applied) => {
      keep(applied.list);
      queryClient.setQueryData(dispatcherKeys.config(), applied.config);
    },
    onError: () => {
      void queryClient.invalidateQueries({ queryKey: dispatcherKeys.all });
    },
  });
}

export function useDismissSuggestion() {
  const queryClient = useQueryClient();
  const keep = useListAnswer();
  return useMutation({
    mutationFn: async (input: { id: string; hidden: boolean }) => {
      const options = { params: { path: { id: input.id } } };
      return unwrap(
        input.hidden
          ? await api.POST('/api/v1/dispatcher/suggestions/{id}/dismiss', options)
          : await api.DELETE('/api/v1/dispatcher/suggestions/{id}/dismiss', options),
      );
    },
    onSuccess: keep,
    onError: () => {
      void queryClient.invalidateQueries({ queryKey: dispatcherKeys.suggestions() });
    },
  });
}
