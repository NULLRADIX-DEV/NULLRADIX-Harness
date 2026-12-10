import { vi } from 'vitest';
import type { Confirmation } from '../shared/api/errors';
import {
  INTERFACE_DEFAULTS,
  type InterfacePatch,
  type InterfaceSettings,
} from '../shared/lib/interfaceSettings';

export type Handler = (request: Request) => Response | Promise<Response>;

export function json(status: number, body: unknown): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { 'content-type': 'application/json' },
  });
}

export function problem(
  status: number,
  code: string,
  detail: string,
  errors: readonly { field: string; message: string }[] = [],
): Response {
  const body = {
    type: 'about:blank',
    title: 'Error',
    status,
    code,
    detail,
    ...(errors.length === 0 ? {} : { errors }),
  };
  return new Response(JSON.stringify(body), {
    status,
    headers: { 'content-type': 'application/problem+json' },
  });
}

export const signedIn: Handler = () => json(200, { kind: 'session', elevatedUntil: null });
export const signedOut: Handler = () => problem(401, 'credentials-missing', 'sign in first');

const defaults: Record<string, Handler> = {
  'GET /api/v1/health': () =>
    json(200, {
      status: 'ok',
      version: '0.1.0',
      apiVersion: 1,
      secrets: { status: 'ready', backend: 'memory' },
    }),
  'GET /api/v1/secrets/status': () => json(200, { status: 'ready', backend: 'memory' }),
  'GET /api/v1/auth/me': signedIn,
  'GET /api/v1/settings/step-up': () => json(200, { required: true }),
  'GET /api/v1/search': () => json(200, { items: [], more: [] }),
  'GET /api/v1/budgets': () => json(200, { items: [] }),
  'GET /api/v1/costs': () =>
    json(200, {
      from: '2026-12-01',
      to: '2026-12-01',
      groupBy: 'day',
      items: [],
      more: false,
      total: {
        runs: 0,
        costUsd: 0,
        inputTokens: 0,
        outputTokens: 0,
        cacheReadTokens: 0,
        cacheWriteTokens: 0,
        runsWithoutCost: 0,
      },
    }),
};

// The interface settings as the daemon keeps them: a patch changes the fields it names.
export function interfaceServer(seed: Partial<InterfaceSettings> = {}) {
  let state: InterfaceSettings = { ...INTERFACE_DEFAULTS, ...seed };
  const patches: InterfacePatch[] = [];
  const routes: Record<string, Handler> = {
    'GET /api/v1/settings/interface': () => json(200, state),
    'PATCH /api/v1/settings/interface': async (request) => {
      const body = (await request.json()) as InterfacePatch;
      patches.push(body);
      state = {
        ...state,
        ...body,
        foldedColumns: { ...state.foldedColumns, ...body.foldedColumns },
        saved: true,
      };
      return json(200, state);
    },
  };
  return {
    routes,
    patches,
    state: () => state,
    // what another window saved: the next read shows it
    saveElsewhere(change: Partial<InterfaceSettings>) {
      state = { ...state, ...change, saved: true };
    },
  };
}

// Routes by "METHOD /path"; unknown routes answer 404. The interface settings start unsaved.
export function fakeApi(handlers: Record<string, Handler> = {}) {
  const routes = { ...defaults, ...interfaceServer().routes, ...handlers };
  const fetch = vi.fn((input: Request) => {
    const route = `${input.method} ${new URL(input.url).pathname}`;
    const handler = routes[route];
    return Promise.resolve(handler ? handler(input.clone()) : problem(404, 'not-found', route));
  });
  vi.stubGlobal('fetch', fetch);
  return {
    fetch,
    set(route: string, handler: Handler) {
      routes[route] = handler;
    },
    get(route: string): Handler | undefined {
      return routes[route];
    },
    requests(route: string): Request[] {
      return fetch.mock.calls
        .map(([request]) => request)
        .filter((request) => `${request.method} ${new URL(request.url).pathname}` === route);
    },
  };
}

// A 409 asking for a confirmation before a risky theme package is installed.
export function confirmation(overrides: Partial<Confirmation>): Response {
  const facts: Confirmation = {
    hasCode: false,
    domains: [],
    claudeTheme: false,
    update: false,
    id: 'night-blue',
    name: 'Night Blue',
    version: '1.0.0',
    sha256: null,
    added: { code: false, claudeTheme: false, domains: [] },
    ...overrides,
  };
  const body = {
    type: 'about:blank',
    title: 'Conflict',
    status: 409,
    code: 'theme-confirmation-required',
    detail: 'the package needs a confirmation',
    confirmation: facts,
  };
  return new Response(JSON.stringify(body), {
    status: 409,
    headers: { 'content-type': 'application/problem+json' },
  });
}
