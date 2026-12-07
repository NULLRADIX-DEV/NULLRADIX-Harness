import { queryOptions, useMutation } from '@tanstack/react-query';
import { useEffect, useRef, useState } from 'react';
import { api, type components } from '../../shared/api/client';
import { unwrap } from '../../shared/api/errors';
import type { ChangeRegistry } from '../../shared/live/registry';

export type SearchHit = components['schemas']['SearchHitDto'];
export type SearchAnswer = components['schemas']['SearchAnswer'];
export type SearchKind = components['schemas']['SearchKindDto'];
export type SearchStatus = components['schemas']['SearchStatusDto'];
export type SearchField = components['schemas']['SearchFieldDto'];
export type LogHit = components['schemas']['LogHitDto'];
export type LogAnswer = components['schemas']['LogAnswer'];
export type LogStop = components['schemas']['LogStopDto'];

export const KINDS: readonly SearchKind[] = ['ticket', 'question', 'note', 'run'];

// The hits per kind a search asks for: the first look, then two steps up to the daemon's cap.
export const LIMIT_STEPS: readonly number[] = [20, 50, 100];

// Time presets looking back from now.
export const SINCE_VALUES = ['24h', '7d', '30d'] as const;
export type Since = (typeof SINCE_VALUES)[number];

const HOUR_MS = 3_600_000;
const SINCE_MS: Readonly<Record<Since, number>> = {
  '24h': 24 * HOUR_MS,
  '7d': 7 * 24 * HOUR_MS,
  '30d': 30 * 24 * HOUR_MS,
};

// The filters the daemon takes; a preset is turned into a start time when the call goes out.
export interface SearchScope {
  projectId: string;
  boardId: string;
  status: readonly SearchStatus[];
  label: readonly string[];
  since: '' | Since;
  from: number | null;
  to: number | null;
}

export const NO_SCOPE: SearchScope = {
  projectId: '',
  boardId: '',
  status: [],
  label: [],
  since: '',
  from: null,
  to: null,
};

export interface SearchRequest extends SearchScope {
  q: string;
  // empty for every kind
  kinds: readonly SearchKind[];
  limit: number;
}

export const searchKeys = {
  all: ['search'] as const,
  list: (request: SearchRequest) => [...searchKeys.all, 'list', request] as const,
};

// Hits show titles and texts of these; a board or project change renames or removes them.
export const searchLive: ChangeRegistry = {
  ticket: [searchKeys.all],
  question: [searchKeys.all],
  note: [searchKeys.all],
  comment: [searchKeys.all],
  board: [searchKeys.all],
  project: [searchKeys.all],
};

function listOf(values: readonly string[]): string | undefined {
  return values.length === 0 ? undefined : values.join(',');
}

// The time window as Unix milliseconds; a preset counts back from the moment of the call.
function timeWindow(scope: SearchScope): { from?: number; to?: number } {
  const from = scope.since === '' ? scope.from : Date.now() - SINCE_MS[scope.since];
  return {
    ...(from === null ? {} : { from }),
    ...(scope.to === null ? {} : { to: scope.to }),
  };
}

function scopeQuery(scope: SearchScope) {
  const status = listOf(scope.status);
  const label = listOf(scope.label);
  return {
    ...(scope.projectId === '' ? {} : { projectId: scope.projectId }),
    ...(scope.boardId === '' ? {} : { boardId: scope.boardId }),
    ...(status === undefined ? {} : { status }),
    ...(label === undefined ? {} : { label }),
    ...timeWindow(scope),
  };
}

export function searchQuery(request: SearchRequest) {
  return queryOptions({
    queryKey: searchKeys.list(request),
    queryFn: async ({ signal }) => {
      const kinds = listOf(request.kinds);
      return unwrap(
        await api.GET('/api/v1/search', {
          params: {
            query: {
              q: request.q,
              limit: request.limit,
              ...(kinds === undefined ? {} : { kinds }),
              ...scopeQuery(request),
            },
          },
          signal,
        }),
      );
    },
  });
}

// The hits of one kind, in the order the daemon ranked them.
export function hitsOf(answer: SearchAnswer | undefined, kind: SearchKind): SearchHit[] {
  return answer?.items.filter((hit) => hit.kind === kind) ?? [];
}

// A search of the output of runs: the words and the filters that apply to runs.
export interface LogRequest {
  q: string;
  scope: SearchScope;
}

interface LogCall {
  signature: string;
  request: LogRequest;
  before: string | undefined;
}

interface LogPages {
  signature: string;
  pages: readonly LogAnswer[];
}

export interface LogSearch {
  // the answers so far, oldest page first
  pages: readonly LogAnswer[];
  pending: boolean;
  error: unknown;
  // starts a new search, or goes on after the last answer when `before` is given
  run: (before?: string) => void;
}

// A mutation, so a refetch after a reconnect never repeats a scan of run output.
export function useLogSearch(request: LogRequest): LogSearch {
  const signature = JSON.stringify(request);
  const [state, setState] = useState<LogPages>({ signature, pages: [] });
  const current = useRef(signature);
  useEffect(() => {
    current.current = signature;
  }, [signature]);
  const mutation = useMutation({
    mutationFn: async ({ request: sent, before }: LogCall) =>
      unwrap(
        await api.GET('/api/v1/search/logs', {
          params: {
            query: {
              q: sent.q,
              ...scopeQuery(sent.scope),
              ...(before === undefined ? {} : { before }),
            },
          },
        }),
      ),
    onSuccess: (answer, { signature: asked, before }) => {
      // an answer to words or filters that changed meanwhile belongs to nobody
      if (current.current !== asked) return;
      setState((previous) => ({
        signature: asked,
        pages:
          before !== undefined && previous.signature === asked
            ? [...previous.pages, answer]
            : [answer],
      }));
    },
  });
  const mine = mutation.variables?.signature === signature;
  return {
    pages: state.signature === signature ? state.pages : [],
    pending: mine && mutation.isPending,
    error: mine ? mutation.error : null,
    run: (before) => {
      mutation.mutate({ signature, request, before });
    },
  };
}
