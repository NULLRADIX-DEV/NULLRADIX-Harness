import type { Team, TeamCard, TeamMessage } from '../features/teams/queries';
import { BOARD_ID } from './boardServer';
import { json, problem, type Handler } from './fakeApi';

export const KEY = 'ARC-0001';
const BASE = `/api/v1/tickets/${KEY}`;

export function teamOf(over: Partial<Team> = {}): Team {
  return {
    id: '0190a0b0-0000-7000-8000-0000000007e1',
    ticketKey: KEY,
    state: 'building',
    origin: 'person',
    round: 1,
    maxRounds: 3,
    members: [],
    parts: [],
    rounds: [],
    spentCents: 0,
    spentTokens: 0,
    createdAt: 1,
    updatedAt: 1,
    version: 4,
    ...over,
  };
}

export function messageOf(seq: number, body: string, over: Partial<TeamMessage> = {}): TeamMessage {
  return {
    id: `0190a0b0-0000-7000-8000-${String(7000 + seq).padStart(12, '0')}`,
    seq,
    kind: 'chat',
    authorKind: 'member',
    role: 'builder',
    body,
    createdAt: 1_000 * seq,
    ...over,
  };
}

export function cardOfTeam(team: Team): TeamCard {
  return {
    ticketKey: team.ticketKey,
    state: team.state,
    round: team.round,
    maxRounds: team.maxRounds,
    partsTotal: team.parts.length,
    partsBuilt: team.parts.filter((part) => part.state === 'built' || part.state === 'merged')
      .length,
    ...(team.holdReason ? { holdReason: team.holdReason } : {}),
  };
}

// In-memory team routes for one ticket; add them to a board server with `api.set`.
export function teamRoutes(initial: Team, messages: TeamMessage[] = []) {
  let team = initial;
  let log = [...messages];
  const posted: string[] = [];
  const stops: number[] = [];
  const resumes: Record<string, unknown>[] = [];
  let refuse: Response | null = null;
  const reads: (number | null)[] = [];

  const routes: Record<string, Handler> = {
    'GET /api/v1/teams': () => json(200, { items: [cardOfTeam(team)] }),
    [`GET ${BASE}/team`]: () => json(200, team),
    [`GET ${BASE}/team-messages`]: (request) => {
      const after = Number(new URL(request.url).searchParams.get('after') ?? 0);
      reads.push(after);
      return json(200, { items: log.filter((item) => item.seq > after), more: false });
    },
    [`POST ${BASE}/team-messages`]: async (request) => {
      const body = (await request.json()) as { body: string };
      posted.push(body.body);
      const added = messageOf(log.length + 1, body.body, { authorKind: 'person' });
      log = [...log, added];
      return json(201, added);
    },
    [`POST ${BASE}/team/stop`]: async (request) => {
      const body = (await request.json()) as { version: number };
      stops.push(body.version);
      if (refuse) return refuse.clone();
      team = { ...team, state: 'stopped', version: team.version + 1 };
      return json(200, team);
    },
    [`POST ${BASE}/team/resume`]: async (request) => {
      const body = (await request.json()) as Record<string, unknown>;
      resumes.push(body);
      if (refuse) return refuse.clone();
      team = { ...team, state: 'building', holdReason: null, version: team.version + 1 };
      return json(200, team);
    },
  };

  return {
    routes,
    posted,
    stops,
    resumes,
    reads,
    team: () => team,
    // what happened elsewhere: the next read shows it
    change(over: Partial<Team>) {
      team = { ...team, ...over, version: team.version + 1 };
    },
    say(message: TeamMessage) {
      log = [...log, message];
    },
    refuseWith(status: number, code: string) {
      refuse = problem(status, code, `refused: ${code}`);
    },
  };
}

export { BOARD_ID };
