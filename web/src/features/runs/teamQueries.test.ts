import { QueryClient } from '@tanstack/react-query';
import { describe, expect, it } from 'vitest';
import { fakeApi, json, problem } from '../../test/fakeApi';
import {
  TEAM_PAGE,
  TEAM_PAGES_MAX,
  runTeamMessagesQuery,
  teamMessageKeys,
  teamMessagesLive,
  type TeamMessage,
} from './teamQueries';

const RUN = '0190a0b0-0000-7000-8000-0000000000f1';
const ROUTE = `GET /api/v1/runs/${RUN}/team-messages`;

function message(seq: number): TeamMessage {
  return {
    id: `id-${String(seq)}`,
    seq,
    authorKind: 'person',
    kind: 'chat',
    body: `body ${String(seq)}`,
    createdAt: seq,
  };
}

const fetchAll = () => new QueryClient().query(runTeamMessagesQuery(RUN));

describe('runTeamMessagesQuery', () => {
  it('reads page after page until the daemon says no more follow', async () => {
    const api = fakeApi({
      [ROUTE]: (request) => {
        const after = Number(new URL(request.url).searchParams.get('after'));
        return after === 0
          ? json(200, { items: [message(1), message(3)], more: true })
          : json(200, { items: [message(4)], more: false });
      },
    });
    expect((await fetchAll()).map((item) => item.seq)).toEqual([1, 3, 4]);
    const sent = api.requests(ROUTE).map((request) => new URL(request.url).searchParams);
    expect(sent.map((query) => [query.get('after'), query.get('limit')])).toEqual([
      ['0', String(TEAM_PAGE)],
      ['3', String(TEAM_PAGE)],
    ]);
  });

  it('gives no messages for a run outside a team', async () => {
    fakeApi({ [ROUTE]: () => json(200, { items: [], more: false }) });
    expect(await fetchAll()).toEqual([]);
  });

  it('stops after the most pages one run reads', async () => {
    const api = fakeApi({
      [ROUTE]: (request) => {
        const after = Number(new URL(request.url).searchParams.get('after'));
        return json(200, { items: [message(after + 1)], more: true });
      },
    });
    expect(await fetchAll()).toHaveLength(TEAM_PAGES_MAX);
    expect(api.requests(ROUTE)).toHaveLength(TEAM_PAGES_MAX);
  });

  it('fails with the refusal of the daemon', async () => {
    fakeApi({ [ROUTE]: () => problem(404, 'run-not-found', 'no such run') });
    await expect(fetchAll()).rejects.toMatchObject({ status: 404 });
  });
});

describe('teamMessagesLive', () => {
  it('reloads on a new message only', () => {
    const keys = [teamMessageKeys.all];
    expect(teamMessagesLive['team-message']).toEqual(keys);
    expect(Object.keys(teamMessagesLive)).toEqual(['team-message']);
    expect(teamMessageKeys.run(RUN).slice(0, 1)).toEqual(teamMessageKeys.all);
  });
});
