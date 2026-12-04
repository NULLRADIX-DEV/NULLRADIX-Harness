import { queryOptions, useQuery } from '@tanstack/react-query';
import { api, type components } from '../../shared/api/client';
import { unwrap } from '../../shared/api/errors';
import { runKeys, type Run } from './queries';

export type RunDetail = components['schemas']['RunDetailDto'];
export type Screenshot = components['schemas']['ScreenshotDto'];

const UUID = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;

export function isUuid(text: string | null | undefined): text is string {
  return text !== null && text !== undefined && UUID.test(text);
}

export function screenshotUrl(runId: string, screenshotId: string): string {
  return `/api/v1/runs/${runId}/screenshots/${screenshotId}`;
}

export function ticketRunsQuery(ticketKey: string) {
  return queryOptions({
    queryKey: [...runKeys.all, 'ticket', ticketKey] as const,
    queryFn: async () =>
      unwrap(await api.GET('/api/v1/runs', { params: { query: { ticketKey } } })).items,
  });
}

export function questionRunsQuery(questionKey: string) {
  return queryOptions({
    queryKey: [...runKeys.all, 'question', questionKey] as const,
    queryFn: async () =>
      unwrap(await api.GET('/api/v1/runs', { params: { query: { questionKey } } })).items,
  });
}

// The run starting a Claude Code session; null when none is recorded.
export function sessionRunQuery(sessionId: string, runName: string | null | undefined) {
  return queryOptions({
    queryKey: [...runKeys.all, 'session', sessionId, runName ?? ''] as const,
    enabled: isUuid(runName),
    queryFn: async (): Promise<Run | null> => {
      if (!isUuid(runName)) return null;
      const list = unwrap(
        await api.GET('/api/v1/runs', { params: { query: { sessionId, runId: runName } } }),
      );
      return list.items[0] ?? null;
    },
  });
}

export function runDetailQuery(runId: string) {
  return queryOptions({
    queryKey: [...runKeys.all, 'detail', runId] as const,
    queryFn: async () =>
      unwrap(await api.GET('/api/v1/runs/{id}', { params: { path: { id: runId } } })),
  });
}

export function useRunDetail(runId: string) {
  return useQuery(runDetailQuery(runId));
}
