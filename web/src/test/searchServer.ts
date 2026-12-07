import type { LogAnswer, LogHit, SearchAnswer, SearchHit } from '../features/search/queries';
import { BOARD_ID, PROJECT_ID, board } from './boardServer';
import { fakeApi, json, type Handler } from './fakeApi';

export const SEARCH = '/api/v1/search';
export const SEARCH_LOGS = '/api/v1/search/logs';
export const COMMENT_ID = '0190a0b0-0000-7000-8000-0000000000f1';
export const RUN_ID = '0190a0b0-0000-7000-8000-0000000000f2';

const MARK_START = '\u0002';
const MARK_END = '\u0003';

// A snippet with the word between the marks of the daemon.
export function marked(before: string, word: string, after: string): string {
  return `${before}${MARK_START}${word}${MARK_END}${after}`;
}

let counter = 0;

export function hit(overrides: Partial<SearchHit> = {}): SearchHit {
  counter += 1;
  return {
    kind: 'ticket',
    id: `0190a0b0-0000-7000-8000-${String(counter).padStart(12, '0')}`,
    key: 'ARC-0042',
    number: null,
    title: 'Style the login',
    field: 'description',
    snippet: marked('Make the ', 'login', ' form calm'),
    projectId: PROJECT_ID,
    projectKey: 'ARC',
    boardId: BOARD_ID,
    boardName: 'Main',
    status: 'backlog',
    labels: [],
    at: 1_700_000_000_000,
    ...overrides,
  };
}

export function answer(items: SearchHit[], more: SearchAnswer['more'] = []): SearchAnswer {
  return { items, more };
}

export function logHit(overrides: Partial<LogHit> = {}): LogHit {
  return {
    runId: RUN_ID,
    runKind: 'work',
    seq: 12,
    snippet: marked('error: cannot find ', 'login', ' module'),
    subjectKey: 'ARC-0042',
    title: 'Style the login',
    at: 1_700_000_100_000,
    ...overrides,
  };
}

export function logAnswer(overrides: Partial<LogAnswer> = {}): LogAnswer {
  return { items: [], skippedRuns: 0, stoppedBy: 'done', before: null, ...overrides };
}

export function params(request: Request | undefined): URLSearchParams {
  return new URL(request?.url ?? 'http://localhost/').searchParams;
}

// A daemon with a project, two boards and the search routes the test sets.
export function searchServer(routes: Record<string, Handler> = {}) {
  return fakeApi({
    'GET /api/v1/projects': () =>
      json(200, {
        items: [
          { id: PROJECT_ID, key: 'ARC', name: 'Arches', createdAt: 1, updatedAt: 1, version: 1 },
        ],
      }),
    'GET /api/v1/boards': () => json(200, { items: [board()] }),
    [`GET ${SEARCH}`]: () => json(200, answer([])),
    [`GET ${SEARCH_LOGS}`]: () => json(200, logAnswer()),
    ...routes,
  });
}
