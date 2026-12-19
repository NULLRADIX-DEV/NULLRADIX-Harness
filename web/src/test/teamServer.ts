import { configView } from './dispatcherFixture';
import { fakeApi, json, problem, type Handler } from './fakeApi';
import type {
  CreateTeamTemplate,
  TeamSettings,
  TeamTemplate,
  TemplateSeat,
  UpdateTeamTemplate,
} from '../features/teamTemplates/queries';
import type { Project } from '../features/projects/queries';

export const ARC_ID = '0190a0b0-0000-7000-8000-000000000001';
export const BEX_ID = '0190a0b0-0000-7000-8000-000000000002';

export function project(id: string, key: string, name: string): Project {
  return { id, key, name, createdAt: 1, updatedAt: 1, version: 1, estimateConfirm: true };
}

export function seat(
  role: TemplateSeat['role'],
  slot: number,
  over: Partial<TemplateSeat> = {},
): TemplateSeat {
  return { role, slot, profileGone: false, ...over };
}

export function members(): TemplateSeat[] {
  return [
    seat('orchestrator', 0, { profile: 'medium' }),
    seat('builder', 0),
    seat('builder', 1),
    seat('reviewer', 0, { profile: 'medium', focus: 'correctness' }),
    seat('reviewer', 1, { profile: 'medium', focus: 'security' }),
  ];
}

let counter = 0;

export function template(name: string, over: Partial<TeamTemplate> = {}): TeamTemplate {
  counter += 1;
  return {
    id: `0190a0b0-0000-7000-8000-0000000010${String(counter).padStart(2, '0')}`,
    projectId: null,
    name,
    isDefault: false,
    maxRounds: 3,
    budgetCents: null,
    budgetTokens: null,
    members: members(),
    problem: null,
    createdAt: 1,
    updatedAt: 1,
    version: 1,
    ...over,
  };
}

interface Row {
  byDefault: boolean | null;
  version: number;
}

// In-memory daemon of the team template and team setting routes.
export function teamServer(
  initial: TeamTemplate[],
  options: { projects?: Project[]; limit?: number; globalSwitch?: Row } = {},
) {
  let rows = [...initial];
  const projects = options.projects ?? [project(ARC_ID, 'ARC', 'Arches')];
  const limit = options.limit ?? 50;
  const switches = new Map<string, Row>();
  if (options.globalSwitch) switches.set('', options.globalSwitch);
  let refuse: Handler | null = null;
  let gate: Promise<void> | null = null;
  const created: CreateTeamTemplate[] = [];
  const patches: { id: string; body: UpdateTeamTemplate }[] = [];
  const deletes: { id: string; version: number }[] = [];
  const puts: { projectId?: string | null; byDefault?: boolean | null; version: number }[] = [];

  function moveDefault(scope: string | null, keep: string) {
    rows = rows.map((row) =>
      row.projectId === scope && row.id !== keep && row.isDefault
        ? { ...row, isDefault: false, version: row.version + 1 }
        : row,
    );
  }

  function settings(scope: string | null): TeamSettings {
    const own = switches.get(scope ?? '');
    const global = switches.get('');
    return {
      projectId: scope,
      byDefault: own?.byDefault ?? null,
      effective: own?.byDefault ?? global?.byDefault ?? false,
      version: own?.version ?? 0,
    };
  }

  function register(id: string) {
    api.set(`PATCH /api/v1/team-templates/${id}`, async (request) => {
      const body = (await request.json()) as UpdateTeamTemplate;
      patches.push({ id, body });
      const answer = takeRefusal(request);
      if (answer) return answer;
      const current = rows.find((row) => row.id === id);
      if (!current) return problem(404, 'team-template-not-found', 'gone');
      if (body.version !== current.version) return problem(409, 'version-conflict', 'stale');
      const next: TeamTemplate = {
        ...current,
        ...(body.name == null ? {} : { name: body.name }),
        ...(body.maxRounds == null ? {} : { maxRounds: body.maxRounds }),
        ...(body.budgetCents === undefined ? {} : { budgetCents: body.budgetCents }),
        ...(body.budgetTokens === undefined ? {} : { budgetTokens: body.budgetTokens }),
        ...(body.members == null ? {} : { members: body.members }),
        ...(body.isDefault == null ? {} : { isDefault: body.isDefault }),
        version: current.version + 1,
      };
      if (body.isDefault === true) moveDefault(current.projectId ?? null, id);
      rows = rows.map((row) => (row.id === id ? next : row));
      return json(200, next);
    });
    api.set(`DELETE /api/v1/team-templates/${id}`, (request) => {
      const version = Number(new URL(request.url).searchParams.get('version'));
      deletes.push({ id, version });
      const answer = takeRefusal(request);
      if (answer) return answer;
      const current = rows.find((row) => row.id === id);
      if (!current) return problem(404, 'team-template-not-found', 'gone');
      if (version !== current.version) return problem(409, 'version-conflict', 'stale');
      if (current.isDefault && current.projectId === null) {
        return problem(409, 'team-template-last-default', 'the global default stays');
      }
      rows = rows.filter((row) => row.id !== id);
      return new Response(null, { status: 204 });
    });
  }

  function takeRefusal(request: Request): Response | null {
    if (!refuse) return null;
    const answer = refuse;
    refuse = null;
    return answer(request) as Response;
  }

  const api = fakeApi({
    'GET /api/v1/projects': () => json(200, { items: projects }),
    'GET /api/v1/dispatcher/config': () => json(200, configView()),
    'GET /api/v1/team-templates': (request) => {
      const scope = new URL(request.url).searchParams.get('projectId');
      const items = rows.filter(
        (row) => row.projectId === scope || (scope !== null && row.projectId === null),
      );
      const own = items.filter((row) => row.projectId !== null);
      const global = items.filter((row) => row.projectId === null);
      return json(200, { items: [...own, ...global] });
    },
    'POST /api/v1/team-templates': async (request) => {
      const body = (await request.json()) as CreateTeamTemplate;
      created.push(body);
      if (gate) {
        const held = gate;
        gate = null;
        await held;
      }
      const answer = takeRefusal(request);
      if (answer) return answer;
      const scope = body.projectId ?? null;
      if (rows.filter((row) => row.projectId === scope).length >= limit) {
        return problem(422, 'team-template-limit', 'a scope holds at most 50');
      }
      if (rows.some((row) => row.projectId === scope && row.name === body.name)) {
        return problem(409, 'team-template-name-taken', 'taken');
      }
      const row = template(body.name, {
        projectId: scope,
        isDefault: body.isDefault ?? false,
        maxRounds: body.maxRounds ?? 3,
        budgetCents: body.budgetCents ?? null,
        budgetTokens: body.budgetTokens ?? null,
        members: body.members,
      });
      if (row.isDefault) moveDefault(scope, row.id);
      rows = [...rows, row];
      register(row.id);
      return json(201, row);
    },
    'GET /api/v1/team-settings': (request) => {
      const scope = new URL(request.url).searchParams.get('projectId');
      return json(200, settings(scope));
    },
    'PUT /api/v1/team-settings': async (request) => {
      const body = (await request.json()) as {
        projectId?: string | null;
        byDefault?: boolean | null;
        version: number;
      };
      puts.push(body);
      const answer = takeRefusal(request);
      if (answer) return answer;
      const scope = body.projectId ?? null;
      const current = switches.get(scope ?? '');
      if (body.version !== (current?.version ?? 0)) {
        return problem(409, 'version-conflict', 'stale');
      }
      if (body.byDefault == null) switches.delete(scope ?? '');
      else switches.set(scope ?? '', { byDefault: body.byDefault, version: body.version + 1 });
      return json(200, settings(scope));
    },
  });
  for (const row of rows) register(row.id);
  return {
    api,
    created,
    patches,
    deletes,
    puts,
    rows: () => rows,
    // the next write answers this instead of working
    refuseNext: (handler: Handler) => {
      refuse = handler;
    },
    // the next create waits until the returned function is called
    holdNextCreate: () => {
      let release: () => void = () => undefined;
      gate = new Promise<void>((resolve) => {
        release = resolve;
      });
      return () => {
        release();
      };
    },
    // another client changed a row: the next read and the next save see it
    change: (id: string, over: Partial<TeamTemplate>) => {
      rows = rows.map((row) =>
        row.id === id ? { ...row, ...over, version: row.version + 1 } : row,
      );
    },
    setSwitch: (scope: string | null, byDefault: boolean | null, version: number) => {
      switches.set(scope ?? '', { byDefault, version });
    },
  };
}

// The item at an index; a missing one fails the test.
export function at<T>(items: readonly T[], index: number): T {
  const found = items[index];
  if (found === undefined) throw new Error(`no item at ${String(index)}`);
  return found;
}
