import { queryOptions, useMutation, useQueryClient } from '@tanstack/react-query';
import { useEffect, useState } from 'react';
import { api, type components } from '../../shared/api/client';
import { ApiProblemError, isUnauthorized, unwrap } from '../../shared/api/errors';
import type { ChangeRegistry } from '../../shared/live/registry';
import { useInvalidate } from '../../shared/query/useInvalidate';
import { recheckSession } from '../session/queries';

export type Run = components['schemas']['RunDto'];
export type RunStatus = components['schemas']['RunStatusDto'];
export type Dispatch = components['schemas']['DispatchDto'];
export type RunKind = components['schemas']['RunKindDto'];
export type AbortCategory = components['schemas']['AbortCategoryDto'];
export type RunUsage = components['schemas']['RunUsageDto'];
type LogLine = components['schemas']['RunLogLineDto'];
// A line of the raw log, which the daemon always gives as text.
export type OutputLine = Omit<LogLine, 'text' | 'event'> & { text: string };

// The daemon broke its promise that the raw log has text for every line.
class RawLogError extends Error {}

function rawLine(line: LogLine): OutputLine {
  if (typeof line.text !== 'string') throw new RawLogError(`line ${String(line.seq)} has no text`);
  return { seq: line.seq, stream: line.stream, text: line.text };
}

// Shown like a refusal, as polling again would only meet the same page.
function invalidOutput(error: RawLogError): ApiProblemError {
  return new ApiProblemError({
    type: 'about:blank',
    title: 'Invalid output',
    status: 502,
    code: 'output-invalid',
    detail: error.message,
  });
}

export const RUN_LIST_LIMIT = 50;
// The daemon's cap per request; one page holds most logs and `more` asks for the rest.
export const OUTPUT_PAGE = 50_000;
export const OUTPUT_POLL_MS = 1000;
export const OUTPUT_RETRY_MS = 3000;

export const runKeys = {
  all: ['runs'] as const,
  list: () => [...runKeys.all, 'list'] as const,
};

export const runsLive: ChangeRegistry = {
  run: [runKeys.all],
};

export function isActive(status: RunStatus): boolean {
  return status === 'starting' || status === 'running';
}

export function runsQuery() {
  return queryOptions({
    queryKey: runKeys.list(),
    queryFn: async () =>
      unwrap(await api.GET('/api/v1/runs', { params: { query: { limit: RUN_LIST_LIMIT } } })).items,
  });
}

export function useCancelRun() {
  const invalidate = useInvalidate(runKeys.all);
  return useMutation({
    mutationFn: async (id: string) =>
      unwrap(await api.POST('/api/v1/runs/{id}/cancel', { params: { path: { id } } })),
    onSettled: invalidate,
  });
}

export interface RunOutputState<T = OutputLine> {
  // Grows in place and keeps its identity; `count` changes with every page, so key memos on it.
  lines: readonly T[];
  count: number;
  finished: boolean;
  // The first page has arrived, so no lines yet means there are none.
  loaded: boolean;
  // The daemon cannot be reached right now; polling goes on.
  retrying: boolean;
  // The daemon refused the output; polling has stopped.
  refused: ApiProblemError | null;
}

// Follows the log of one run until it ends, as text or with its events as values.
function useRunLog<T>(
  runId: string,
  raw: boolean,
  convert: (line: LogLine) => T,
): RunOutputState<T> {
  const client = useQueryClient();
  const [state, setState] = useState<RunOutputState<T>>({
    lines: [],
    count: 0,
    finished: false,
    loaded: false,
    retrying: false,
    refused: null,
  });

  useEffect(() => {
    let stopped = false;
    let timer: ReturnType<typeof setTimeout> | undefined;
    let after = 0;
    // appended to in place: a page costs its own size, not the size of the log so far
    const received: T[] = [];

    async function poll() {
      try {
        const page = unwrap(
          await api.GET('/api/v1/runs/{id}/log', {
            params: { path: { id: runId }, query: { after, limit: OUTPUT_PAGE, raw } },
          }),
        );
        if (stopped) return;
        // the whole page is checked first, so a bad one skips no line
        const lines = page.lines.map(convert);
        after = page.lastSeq;
        for (const next of lines) received.push(next);
        setState({
          lines: received,
          count: received.length,
          finished: page.finished,
          loaded: true,
          retrying: false,
          refused: null,
        });
        if (page.finished) {
          // the list may not have heard of the end yet
          void client.invalidateQueries({ queryKey: runKeys.all });
          return;
        }
        // a page cut at the daemon's limit means more is waiting right away
        timer = setTimeout(() => void poll(), page.more ? 0 : OUTPUT_POLL_MS);
      } catch (error) {
        if (stopped) return;
        if (error instanceof RawLogError) {
          setState((previous) => ({ ...previous, retrying: false, refused: invalidOutput(error) }));
          return;
        }
        if (error instanceof ApiProblemError && error.status < 500) {
          if (isUnauthorized(error)) void recheckSession(client);
          setState((previous) => ({ ...previous, retrying: false, refused: error }));
          return;
        }
        setState((previous) => ({ ...previous, retrying: true }));
        timer = setTimeout(() => void poll(), OUTPUT_RETRY_MS);
      }
    }

    void poll();
    return () => {
      stopped = true;
      clearTimeout(timer);
    };
  }, [client, runId, raw, convert]);

  return state;
}

// Follows the output of one run as written until it ends; mount it per run so state starts empty.
export function useRunOutput(runId: string): RunOutputState {
  return useRunLog(runId, true, rawLine);
}

const asEntry = (line: LogLine): LogLine => line;

// Follows the log of one run with its events as values, for the timeline.
export function useRunEvents(runId: string): RunOutputState<LogLine> {
  return useRunLog(runId, false, asEntry);
}
