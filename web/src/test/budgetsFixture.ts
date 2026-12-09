import type { Budget, CreateBudgetInput, UpdateBudgetInput } from '../features/costs/budgetQueries';
import { json, problem, type fakeApi } from './fakeApi';

export const PROJECT_ARC = '0190a0b0-0000-7000-8000-000000000001';
export const ACCOUNT_MAIN = '0190a0b0-0000-7000-8000-0000000000a1';

// The two local days the budget tests live on: 8 Dec 2026 and the one after.
export const DAY_START = new Date(2026, 11, 8).getTime();
export const DAY_END = new Date(2026, 11, 9).getTime();

export function budgetId(number: number): string {
  return `0190a0b0-0000-7000-8000-${String(7000 + number).padStart(12, '0')}`;
}

export function standing(overrides: Partial<Budget['standing']> = {}): Budget['standing'] {
  return {
    periodStartsAt: DAY_START,
    periodEndsAt: DAY_END,
    spentUsd: 2,
    spentTokens: 0,
    percent: 20,
    state: 'ok',
    ...overrides,
  };
}

// A day budget of all runs with a ten dollar limit, at 20 percent.
export function budget(number: number, overrides: Partial<Budget> = {}): Budget {
  return {
    id: budgetId(number),
    scope: 'all',
    period: 'day',
    limitUsd: 10,
    limitTokens: null,
    releasedUntil: null,
    createdAt: 1,
    updatedAt: 1,
    version: 1,
    standing: standing(),
    ...overrides,
  };
}

export function arcBudget(number: number, overrides: Partial<Budget> = {}): Budget {
  return budget(number, {
    scope: 'project',
    projectId: PROJECT_ARC,
    projectKey: 'ARC',
    projectName: 'Arches',
    period: 'month',
    ...overrides,
  });
}

export const PROJECTS = {
  items: [
    { id: PROJECT_ARC, key: 'ARC', name: 'Arches', createdAt: 1, updatedAt: 1, version: 1 },
    {
      id: '0190a0b0-0000-7000-8000-000000000002',
      key: 'OPS',
      name: 'Operations',
      createdAt: 1,
      updatedAt: 1,
      version: 1,
    },
  ],
};

export const ACCOUNTS = {
  accountsDir: '/accounts',
  items: [{ id: ACCOUNT_MAIN, name: 'Main account' }],
};

export interface BudgetCalls {
  created: CreateBudgetInput[];
  updated: UpdateBudgetInput[];
  deleted: { id: string; version: number }[];
  released: { id: string; version: number }[];
}

// The budget routes of a daemon, noting what was sent.
export function budgetServer(api: ReturnType<typeof fakeApi>, seed: Budget[] = []) {
  let items = [...seed];
  const calls: BudgetCalls = { created: [], updated: [], deleted: [], released: [] };
  let next = 100;

  function find(id: string, version: number | null): Budget | Response {
    const found = items.find((item) => item.id === id);
    if (!found) return problem(404, 'budget-not-found', 'budget does not exist');
    if (version !== null && version !== found.version) {
      return problem(409, 'version-conflict', 'the budget changed');
    }
    return found;
  }

  function replace(changed: Budget) {
    items = items.map((item) => (item.id === changed.id ? changed : item));
    return changed;
  }

  function register(id: string) {
    const path = `/api/v1/budgets/${id}`;
    api.set(`PATCH ${path}`, async (request) => {
      const body = (await request.json()) as Omit<UpdateBudgetInput, 'id'>;
      calls.updated.push({ id, ...body });
      const found = find(id, body.version);
      if (found instanceof Response) return found;
      const limits = {
        ...('limitUsd' in body ? { limitUsd: body.limitUsd ?? null } : {}),
        ...('limitTokens' in body ? { limitTokens: body.limitTokens ?? null } : {}),
      };
      return json(200, replace({ ...found, ...limits, version: found.version + 1 }));
    });
    api.set(`DELETE ${path}`, (request) => {
      const version = Number(new URL(request.url).searchParams.get('version'));
      calls.deleted.push({ id, version });
      const found = find(id, version);
      if (found instanceof Response) return found;
      items = items.filter((item) => item.id !== id);
      return new Response(null, { status: 204 });
    });
    api.set(`POST ${path}/release`, async (request) => {
      const body = (await request.json()) as { version: number };
      calls.released.push({ id, version: body.version });
      const found = find(id, body.version);
      if (found instanceof Response) return found;
      if (found.standing.state !== 'reached') {
        return problem(409, 'budget-not-reached', 'nothing to release');
      }
      return json(
        200,
        replace({
          ...found,
          releasedUntil: found.standing.periodEndsAt,
          version: found.version + 1,
          standing: { ...found.standing, state: 'released' },
        }),
      );
    });
  }

  for (const item of items) register(item.id);
  api.set('GET /api/v1/budgets', () => json(200, { items }));
  api.set('POST /api/v1/budgets', async (request) => {
    const body = (await request.json()) as CreateBudgetInput;
    calls.created.push(body);
    next += 1;
    const created = budget(next, {
      scope: body.scope,
      period: body.period,
      limitUsd: body.limitUsd ?? null,
      limitTokens: body.limitTokens ?? null,
      ...(body.scope === 'project'
        ? { projectId: body.projectId ?? null, projectKey: 'ARC', projectName: 'Arches' }
        : {}),
      ...(body.scope === 'account'
        ? { accountId: body.accountId ?? null, accountName: 'Main account' }
        : {}),
    });
    items = [...items, created];
    register(created.id);
    return json(201, created);
  });
  api.set('GET /api/v1/projects', () => json(200, PROJECTS));
  api.set('GET /api/v1/accounts', () => json(200, ACCOUNTS));
  return {
    calls,
    items: () => items,
    // a change made by another client
    changeElsewhere(id: string, change: Partial<Budget>) {
      items = items.map((item) =>
        item.id === id ? { ...item, ...change, version: item.version + 1 } : item,
      );
    },
  };
}
