import type { Repository, Runner } from '../features/boards/manage';
import type { Board } from '../features/boards/queries';
import type { Project } from '../features/projects/queries';
import type { Ticket } from '../features/tickets/queries';
import { BOARD_ID, PROJECT_ID, board, cardOf, ticket } from './boardServer';
import { fakeApi, json, problem } from './fakeApi';

export const RUNNER_ID = '0190a0b0-0000-7000-8000-0000000000d1';
export const REPOSITORY_ID = '0190a0b0-0000-7000-8000-0000000000e1';

export function project(overrides: Partial<Project> = {}): Project {
  return {
    id: PROJECT_ID,
    key: 'ARC',
    name: 'Arches',
    createdAt: 1,
    updatedAt: 1,
    version: 1,
    estimateConfirm: true,
    ...overrides,
  };
}

// A board of the first project, named by its number.
export function boardNumber(number: number, overrides: Partial<Board> = {}): Board {
  return board({
    id: `0190a0b0-0000-7000-8000-${String(0xb0 + number).padStart(12, '0')}`,
    name: `Board ${String(number)}`,
    ...overrides,
  });
}

interface Options {
  projects?: Project[];
  boards?: Board[];
  tickets?: Ticket[];
}

// In-memory daemon for the project, board, runner and repository routes of the board page.
export function boardAdminServer(options: Options = {}) {
  const projects = [...(options.projects ?? [project()])];
  let boards = [...(options.boards ?? [board()])];
  let tickets = [...(options.tickets ?? [])];
  const refusals = new Map<string, Response>();
  const runner: Runner = { id: RUNNER_ID, name: 'local', os: 'linux', local: true };
  let checkout: Repository | null = null;

  const api = fakeApi({
    'GET /api/v1/projects': () => json(200, { items: projects }),
    'GET /api/v1/boards': () => json(200, { items: boards.map(counted) }),
    'GET /api/v1/cards': (request) => {
      const boardId = new URL(request.url).searchParams.get('boardId');
      const items = tickets.filter((item) => item.boardId === boardId).map(cardOf);
      return json(200, { items });
    },
    'GET /api/v1/runners': () => json(200, { items: [runner] }),
    'GET /api/v1/repositories': () => json(200, { items: checkout ? [checkout] : [] }),
    'POST /api/v1/projects': async (request) => {
      const body = (await request.json()) as { key: string; name: string };
      const response = refused('POST project');
      if (response) return response;
      const id = `0190a0b0-0000-7000-8000-${String(0xf00 + projects.length + 1).padStart(12, '0')}`;
      const created = project({ id, ...body });
      projects.push(created);
      register(created);
      return json(201, created);
    },
  });

  // the daemon counts the open tickets of a board itself
  function counted(item: Board): Board {
    const open = tickets.filter(
      (each) => each.boardId === item.id && each.status !== 'done' && each.status !== 'not-needed',
    );
    return { ...item, openTickets: open.length };
  }

  function patch(id: string, change: Partial<Board>): Board {
    const current = boards.find((item) => item.id === id);
    if (!current) throw new Error(`no board ${id}`);
    const next = { ...current, ...change, version: current.version + 1 };
    boards = boards.map((item) => (item.id === id ? next : item));
    return next;
  }

  function refused(key: string): Response | undefined {
    const response = refusals.get(key);
    refusals.delete(key);
    return response;
  }

  function stale(id: string, version: number): Response | null {
    const current = boards.find((item) => item.id === id);
    if (!current) return problem(404, 'board-not-found', `board ${id} does not exist`);
    if (current.version !== version) return problem(409, 'version-conflict', 'the board changed');
    return null;
  }

  function register(owner: Project) {
    const base = `/api/v1/projects/${owner.id}/boards`;
    api.set(`POST ${base}`, async (request) => {
      const body = (await request.json()) as { name: string };
      const response = refused('POST board');
      if (response) return response;
      const created = boardNumber(boards.length + 1, {
        projectId: owner.id,
        projectKey: owner.key,
        name: body.name,
      });
      boards = [...boards, created];
      register(owner);
      return json(201, counted(created));
    });
    for (const each of boards.filter((item) => item.projectId === owner.id)) {
      const path = `${base}/${each.id}`;
      api.set(`PATCH ${path}`, async (request) => {
        const body = (await request.json()) as { name: string; version: number };
        const response = refused('PATCH board') ?? stale(each.id, body.version);
        return response ?? json(200, counted(patch(each.id, { name: body.name })));
      });
      api.set(`DELETE ${path}`, (request) => {
        const query = new URL(request.url).searchParams;
        const response = refused('DELETE board') ?? stale(each.id, Number(query.get('version')));
        if (response) return response;
        const doomed = tickets.filter((item) => item.boardId === each.id);
        const open = doomed.filter(
          (item) => item.status !== 'done' && item.status !== 'not-needed',
        );
        if (open.length > 0 && query.get('deleteOpenTickets') !== 'true') {
          return problem(422, 'board-has-open-tickets', 'the board still has open tickets');
        }
        boards = boards.filter((item) => item.id !== each.id);
        tickets = tickets.filter((item) => item.boardId !== each.id);
        return json(200, { deletedTickets: doomed.map((item) => item.key) });
      });
      api.set(`POST ${path}/ticket-imports`, async (request) => {
        const body = (await request.json()) as { ticketKeys: string[] };
        const response = refused('POST import');
        if (response) return response;
        const moved: Ticket[] = [];
        for (const key of body.ticketKeys) {
          const found = tickets.find((item) => item.key === key);
          if (found === undefined) return problem(404, 'ticket-not-found', `no ${key}`);
          moved.push({ ...found, boardId: each.id, version: found.version + 1 });
        }
        tickets = tickets.map((item) => moved.find((next) => next.key === item.key) ?? item);
        return json(200, { moved });
      });
      api.set(`PUT ${path}/repository`, async (request) => {
        const body = (await request.json()) as { runnerId: string; path: string; version: number };
        const response = refused('PUT repository') ?? stale(each.id, body.version);
        if (response) return response;
        checkout = {
          id: REPOSITORY_ID,
          name: 'Arches',
          checkouts: [{ runnerId: body.runnerId, path: body.path }],
        };
        return json(
          200,
          counted(patch(each.id, { repositoryId: REPOSITORY_ID, repositoryName: 'Arches' })),
        );
      });
      api.set(`DELETE ${path}/repository`, (request) => {
        const version = Number(new URL(request.url).searchParams.get('version'));
        const response = refused('DELETE repository') ?? stale(each.id, version);
        if (response) return response;
        return json(200, counted(patch(each.id, { repositoryId: null, repositoryName: null })));
      });
    }
  }

  for (const owner of projects) register(owner);

  return {
    api,
    boards: () => boards,
    // The next request of this kind fails with the response, such as "POST board".
    refuseNext(kind: string, response: Response) {
      refusals.set(kind, response);
    },
    // Another client changed the board; the next request based on the old version fails.
    bumpElsewhere(id: string, change: Partial<Board> = {}) {
      patch(id, change);
    },
    // Another client moved the ticket to a board; the next list of cards shows it there.
    moveTicket(key: string, boardId: string) {
      tickets = tickets.map((item) => (item.key === key ? { ...item, boardId } : item));
    },
    // A ticket another client made; the daemon counts it on the next list of boards.
    addTicket(overrides: Partial<Ticket> = {}) {
      tickets = [
        ...tickets,
        ticket({ number: tickets.length + 1, boardId: BOARD_ID, ...overrides }),
      ];
    },
  };
}
