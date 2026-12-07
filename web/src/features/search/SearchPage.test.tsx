import { act, fireEvent, screen, waitFor, within } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { describe, expect, it } from 'vitest';
import { BOARD_ID, PROJECT_ID } from '../../test/boardServer';
import { FakeEventSource } from '../../test/eventSource';
import { json, problem } from '../../test/fakeApi';
import { renderApp } from '../../test/renderApp';
import { logPage, runDetail } from '../../test/runFixtures';
import {
  COMMENT_ID,
  RUN_ID,
  SEARCH,
  SEARCH_LOGS,
  answer,
  hit,
  logAnswer,
  logHit,
  marked,
  params,
  searchServer,
} from '../../test/searchServer';
import { choose } from '../../test/select';

type Server = ReturnType<typeof searchServer>;

function searches(api: Server): URLSearchParams[] {
  return api.requests(`GET ${SEARCH}`).map((request) => params(request));
}

function logSearches(api: Server): URLSearchParams[] {
  return api.requests(`GET ${SEARCH_LOGS}`).map((request) => params(request));
}

function field() {
  return screen.getByRole('searchbox', { name: 'Words to search for' });
}

function group(name: string) {
  return within(screen.getByRole('region', { name }));
}

function many(count: number, overrides: (at: number) => Parameters<typeof hit>[0] = () => ({})) {
  return Array.from({ length: count }, (_, at) =>
    hit({
      key: `ARC-${String(at + 1).padStart(4, '0')}`,
      title: `Ticket ${String(at + 1)}`,
      ...overrides(at),
    }),
  );
}

describe('SearchPage address', () => {
  it('asks the daemon for the words and filters of the address', async () => {
    const api = searchServer();
    renderApp(
      `/search?q=login&kinds=note,ticket&project=arc&board=${BOARD_ID}&status=blocked,open&label=ui,%20db&since=7d`,
    );
    await waitFor(() => {
      expect(searches(api)).toHaveLength(1);
    });
    const sent = searches(api)[0];
    expect(sent?.get('q')).toBe('login');
    expect(sent?.get('kinds')).toBe('ticket,note');
    expect(sent?.get('projectId')).toBe(PROJECT_ID);
    expect(sent?.get('boardId')).toBe(BOARD_ID);
    expect(sent?.get('status')).toBe('blocked,open');
    expect(sent?.get('label')).toBe('ui,db');
    expect(sent?.get('limit')).toBe('20');
    const week = 7 * 24 * 3_600_000;
    expect(Math.abs(Number(sent?.get('from')) - (Date.now() - week))).toBeLessThan(60_000);
    expect(sent?.has('to')).toBe(false);
  });

  it('turns a range of days into milliseconds, the last day included', async () => {
    const api = searchServer();
    renderApp('/search?q=login&from=2026-12-01&to=2026-12-05');
    await waitFor(() => {
      expect(searches(api)).toHaveLength(1);
    });
    expect(searches(api)[0]?.get('from')).toBe(String(new Date(2026, 11, 1).getTime()));
    expect(searches(api)[0]?.get('to')).toBe(String(new Date(2026, 11, 6).getTime()));
  });

  it('puts typed words into the address and asks once they rest', async () => {
    const api = searchServer();
    const { router } = renderApp('/search');
    await userEvent.type(field(), 'login');
    await waitFor(() => {
      expect(router.state.location.search).toBe('?q=login');
    });
    await waitFor(() => {
      expect(searches(api).map((sent) => sent.get('q'))).toEqual(['login']);
    });
  });

  it('searches at once on Enter', async () => {
    const api = searchServer();
    const { router } = renderApp('/search');
    await userEvent.type(field(), 'login{Enter}');
    expect(router.state.location.search).toBe('?q=login');
    await waitFor(() => {
      expect(searches(api)).toHaveLength(1);
    });
  });

  it('writes the filters to the address', async () => {
    searchServer();
    const { router } = renderApp('/search?q=login');
    await userEvent.click(await screen.findByRole('button', { name: 'Filters' }));
    const filters = within(screen.getByRole('group', { name: 'Filters' }));

    await userEvent.click(filters.getByRole('button', { name: 'Notes' }));
    expect(router.state.location.search).toBe('?q=login&kinds=ticket%2Cquestion%2Crun');

    await userEvent.click(filters.getByRole('button', { name: 'Blocked' }));
    await userEvent.click(filters.getByRole('button', { name: 'Open' }));
    expect(new URLSearchParams(router.state.location.search).get('status')).toBe('blocked,open');

    await choose(filters.getByRole('combobox', { name: 'Project' }), /ARC Arches/);
    await choose(filters.getByRole('combobox', { name: 'Board' }), 'Main');
    await choose(filters.getByRole('combobox', { name: 'Time' }), 'Last 30 days');
    const written = new URLSearchParams(router.state.location.search);
    expect(written.get('project')).toBe('ARC');
    expect(written.get('board')).toBe(BOARD_ID);
    expect(written.get('since')).toBe('30d');

    fireEvent.change(filters.getByLabelText('From'), { target: { value: '2026-12-01' } });
    const ranged = new URLSearchParams(router.state.location.search);
    expect(ranged.get('from')).toBe('2026-12-01');
    expect(ranged.has('since')).toBe(false);

    await userEvent.type(filters.getByPlaceholderText('Labels, comma separated'), 'ui, db');
    await waitFor(() => {
      expect(new URLSearchParams(router.state.location.search).get('label')).toBe('ui, db');
    });
  });

  it('clears the filters and keeps the words', async () => {
    const api = searchServer();
    const { router } = renderApp('/search?q=login&kinds=ticket&status=done&since=24h');
    // filters in the address open the panel
    await userEvent.click(await screen.findByRole('button', { name: 'Clear filters' }));
    expect(router.state.location.search).toBe('?q=login');
    await waitFor(() => {
      expect(searches(api).at(-1)?.has('kinds')).toBe(false);
    });
  });

  it('keeps at least one kind', async () => {
    searchServer();
    const { router } = renderApp('/search?q=login&kinds=run');
    await userEvent.click(await screen.findByRole('button', { name: 'Runs' }));
    expect(router.state.location.search).toBe('?q=login&kinds=run');
  });

  it('shows no hint of a search before there are words', async () => {
    const api = searchServer();
    renderApp('/search');
    expect(await screen.findByText('Search the text of your work')).toBeInTheDocument();
    expect(searches(api)).toHaveLength(0);
    expect(screen.queryByRole('region', { name: 'Logs' })).toBeNull();
  });

  it('has no entry in the navigation', async () => {
    searchServer();
    renderApp('/search');
    await screen.findByRole('heading', { name: 'Search' });
    expect(screen.queryByRole('link', { name: 'Search' })).toBeNull();
  });
});

describe('SearchPage hits', () => {
  it('groups hits by kind, in the order of the daemon, with marks from the snippet', async () => {
    searchServer({
      [`GET ${SEARCH}`]: () =>
        json(
          200,
          answer([
            hit({ key: 'ARC-0042', title: 'Style the login' }),
            hit({ key: 'ARC-0043', title: 'Login errors', labels: ['ui'] }),
            hit({ kind: 'question', key: 'ARC-Q0007', title: 'Which login?', boardId: null }),
            hit({ kind: 'note', key: null, number: 3, title: 'Login is slow', status: 'open' }),
            hit({ kind: 'run', title: 'Style the login', status: 'failed', field: 'error' }),
          ]),
        ),
    });
    renderApp('/search?q=login');
    await screen.findByRole('region', { name: 'Runs' });
    const headings = screen.getAllByRole('heading', { level: 2 });
    expect(headings.map((heading) => heading.textContent)).toEqual([
      'Tickets',
      'Questions',
      'Notes',
      'Runs',
      'Logs',
    ]);
    const tickets = group('Tickets');
    expect(tickets.getAllByRole('listitem')).toHaveLength(2);
    expect(tickets.getByText('2')).toBeInTheDocument();
    expect(tickets.getByText('ui')).toBeInTheDocument();
    const first = within(tickets.getByRole('link', { name: /Style the login/ }));
    expect(first.getByText('login', { selector: 'mark' })).toBeInTheDocument();
    expect(first.getByText('ARC-0042')).toBeInTheDocument();
    expect(first.getByText('Backlog')).toBeInTheDocument();
    expect(first.getByText('Description')).toBeInTheDocument();
    expect(group('Notes').getByText('#3')).toBeInTheDocument();
    expect(group('Runs').getByText('Failed')).toBeInTheDocument();
    expect(screen.getByText('5 hits')).toHaveAttribute('role', 'status');
  });

  it('shows the marks as elements, never as html', async () => {
    searchServer({
      [`GET ${SEARCH}`]: () =>
        json(200, answer([hit({ snippet: marked('<b>bold</b> ', 'login', '') })])),
    });
    renderApp('/search?q=login');
    const link = await screen.findByRole('link', { name: /Style the login/ });
    expect(link.querySelector('b')).toBeNull();
    expect(link).toHaveTextContent('<b>bold</b> login');
  });

  it('shows only the kinds the filter keeps', async () => {
    searchServer({
      [`GET ${SEARCH}`]: () =>
        json(
          200,
          answer([hit(), hit({ kind: 'note', key: null, number: 3, title: 'Login is slow' })]),
        ),
    });
    renderApp('/search?q=login&kinds=note');
    expect(await screen.findByRole('region', { name: 'Notes' })).toBeInTheDocument();
    expect(screen.queryByRole('region', { name: 'Tickets' })).toBeNull();
    expect(screen.queryByRole('region', { name: 'Logs' })).toBeNull();
  });

  it('says so when nothing is found, and clears the filters from there', async () => {
    const api = searchServer();
    const { router } = renderApp('/search?q=login&status=done');
    expect(await screen.findByText('Nothing found')).toBeInTheDocument();
    // the open panel has the button, so the hint of the empty list does not repeat it
    expect(screen.getAllByRole('button', { name: 'Clear filters' })).toHaveLength(1);
    await userEvent.click(screen.getByRole('button', { name: 'Filters (on)' }));
    await userEvent.click(screen.getByRole('button', { name: 'Clear filters' }));
    expect(router.state.location.search).toBe('?q=login');
    await waitFor(() => {
      expect(searches(api)).toHaveLength(2);
    });
  });

  it('shows no clear button for words alone', async () => {
    searchServer();
    renderApp('/search?q=login');
    expect(await screen.findByText('Nothing found')).toBeInTheDocument();
    expect(screen.queryByRole('button', { name: 'Clear filters' })).toBeNull();
  });

  it('shows a loading state while the daemon answers', async () => {
    let release: (() => void) | null = null;
    searchServer({
      [`GET ${SEARCH}`]: () =>
        new Promise<Response>((resolve) => {
          release = () => {
            resolve(json(200, answer([hit()])));
          };
        }),
    });
    renderApp('/search?q=login');
    expect(await screen.findByText('Loading hits')).toBeInTheDocument();
    await waitFor(() => {
      expect(release).not.toBeNull();
    });
    act(() => {
      release?.();
    });
    expect(await screen.findByRole('link', { name: /Style the login/ })).toBeInTheDocument();
    expect(screen.queryByText('Loading hits')).toBeNull();
  });

  it('refuses a project the daemon does not know', async () => {
    const api = searchServer();
    renderApp('/search?q=login&project=NOPE');
    expect(await screen.findByText('No project has the key NOPE.')).toBeInTheDocument();
    expect(searches(api)).toHaveLength(0);
  });
});

describe('SearchPage show more', () => {
  it('asks for more per kind in steps up to the cap', async () => {
    const api = searchServer({
      [`GET ${SEARCH}`]: (request) => {
        const limit = Number(params(request).get('limit'));
        return json(200, answer(many(limit), ['ticket']));
      },
    });
    renderApp('/search?q=login');
    const tickets = await screen.findByRole('region', { name: 'Tickets' });
    await waitFor(() => {
      expect(within(tickets).getAllByRole('listitem')).toHaveLength(20);
    });
    expect(within(tickets).getByText('20+')).toBeInTheDocument();

    await userEvent.click(screen.getByRole('button', { name: 'Show more tickets' }));
    await waitFor(() => {
      expect(within(tickets).getAllByRole('listitem')).toHaveLength(50);
    });
    await userEvent.click(screen.getByRole('button', { name: 'Show more tickets' }));
    await waitFor(() => {
      expect(within(tickets).getAllByRole('listitem')).toHaveLength(100);
    });
    expect(searches(api).map((sent) => sent.get('limit'))).toEqual(['20', '50', '100']);
    expect(screen.queryByRole('button', { name: 'Show more tickets' })).toBeNull();
    expect(screen.getByText(/Showing the first 100/)).toBeInTheDocument();
  });

  it('offers no more when the daemon has no more', async () => {
    searchServer({ [`GET ${SEARCH}`]: () => json(200, answer(many(3))) });
    renderApp('/search?q=login');
    await screen.findByRole('region', { name: 'Tickets' });
    expect(screen.queryByRole('button', { name: /Show more/ })).toBeNull();
  });

  it('starts at the first step again when the words change', async () => {
    const api = searchServer({
      [`GET ${SEARCH}`]: (request) =>
        json(200, answer(many(Number(params(request).get('limit'))), ['ticket'])),
    });
    renderApp('/search?q=login');
    await screen.findByRole('region', { name: 'Tickets' });
    await userEvent.click(await screen.findByRole('button', { name: 'Show more tickets' }));
    await waitFor(() => {
      expect(searches(api).map((sent) => sent.get('limit'))).toEqual(['20', '50']);
    });
    await userEvent.type(field(), ' form{Enter}');
    await waitFor(() => {
      expect(searches(api).at(-1)?.get('q')).toBe('login form');
    });
    expect(searches(api).at(-1)?.get('limit')).toBe('20');
  });
});

describe('SearchPage open targets', () => {
  const items = [
    hit({ key: 'ARC-0042', title: 'Style the login' }),
    hit({
      key: 'ARC-0043',
      title: 'Login errors',
      field: 'comment',
      commentId: COMMENT_ID,
    }),
    hit({ kind: 'question', key: 'ARC-Q0007', title: 'Which login?', boardId: null }),
    hit({ kind: 'note', key: null, number: 3, title: 'Login is slow', status: 'open' }),
  ];

  it('links each hit to its ticket, comment, question or note', async () => {
    searchServer({ [`GET ${SEARCH}`]: () => json(200, answer(items)) });
    renderApp('/search?q=login');
    const href = async (name: RegExp) =>
      (await screen.findByRole('link', { name })).getAttribute('href');
    expect(await href(/Style the login/)).toBe('/board?ticket=ARC-0042');
    expect(await href(/Login errors/)).toBe(`/board?ticket=ARC-0043&comment=${COMMENT_ID}`);
    expect(await href(/Which login/)).toBe('/questions?question=ARC-Q0007');
    expect(await href(/Login is slow/)).toBe(`/board?board=${BOARD_ID}&notes=1&note=3`);
  });

  it('opens a ticket on its board with the keyboard', async () => {
    searchServer({ [`GET ${SEARCH}`]: () => json(200, answer(items)) });
    const { router } = renderApp('/search?q=login');
    const link = await screen.findByRole('link', { name: /Style the login/ });
    link.focus();
    await userEvent.keyboard('{Enter}');
    await waitFor(() => {
      expect(router.state.location.pathname).toBe('/board');
    });
    expect(router.state.location.search).toBe('?ticket=ARC-0042');
    expect(router.state.location.state).toEqual({ visitBoard: BOARD_ID });
  });

  it('shows a run in a dialog instead of leaving', async () => {
    const run = hit({ kind: 'run', title: 'Style the login', status: 'failed', field: 'error' });
    const api = searchServer({
      [`GET ${SEARCH}`]: () => json(200, answer([run])),
      [`GET /api/v1/runs/${run.id}`]: () => json(200, runDetail({ id: run.id })),
      [`GET /api/v1/runs/${run.id}/log`]: () => json(200, logPage([])),
    });
    const { router } = renderApp('/search?q=login');
    await userEvent.click(await screen.findByRole('button', { name: /Style the login/ }));
    const dialog = await screen.findByRole('dialog', { name: 'Run of ARC-0042' });
    expect(await within(dialog).findByRole('region', { name: /Run ARC-0001 work/ })).toBeVisible();
    expect(router.state.location.pathname).toBe('/search');
    expect(api.requests(`GET /api/v1/runs/${run.id}`).length).toBeGreaterThan(0);
    await userEvent.keyboard('{Escape}');
    expect(screen.queryByRole('dialog')).toBeNull();
  });
});

describe('SearchPage errors', () => {
  it('says why words cannot be searched, without a retry', async () => {
    searchServer({
      [`GET ${SEARCH}`]: () =>
        problem(422, 'search-query-invalid', 'a word holds a control character'),
    });
    renderApp('/search?q=login');
    const alert = await screen.findByRole('alert');
    expect(alert).toHaveTextContent(/cannot be searched/);
    expect(alert).toHaveTextContent(/at most 20 words/);
    expect(screen.queryByRole('button', { name: 'Try again' })).toBeNull();
  });

  it('asks for a word when the daemon finds none', async () => {
    searchServer({
      [`GET ${SEARCH}`]: () => problem(422, 'search-query-empty', 'the query is empty'),
    });
    renderApp('/search?q=login');
    expect(await screen.findByRole('alert')).toHaveTextContent('Type a word to search for.');
  });

  it('shows the detail of another refusal', async () => {
    searchServer({
      [`GET ${SEARCH}`]: () =>
        problem(422, 'search-board-project', 'the board is of another project'),
    });
    renderApp('/search?q=login');
    expect(await screen.findByRole('alert')).toHaveTextContent('the board is of another project');
  });

  it('offers to try again after a failure of the daemon', async () => {
    let fail = true;
    const api = searchServer({
      [`GET ${SEARCH}`]: () =>
        fail ? problem(500, 'internal', 'broken') : json(200, answer([hit()])),
    });
    renderApp('/search?q=login');
    expect(await screen.findByRole('alert')).toHaveTextContent('The search failed.');
    fail = false;
    await userEvent.click(screen.getByRole('button', { name: 'Try again' }));
    expect(await screen.findByRole('link', { name: /Style the login/ })).toBeInTheDocument();
    expect(searches(api)).toHaveLength(2);
  });
});

describe('SearchPage live refresh', () => {
  it.each(['ticket', 'question', 'note', 'comment'])(
    'searches again after a %s changed',
    async (entity) => {
      let title = 'Style the login';
      const api = searchServer({
        [`GET ${SEARCH}`]: () => json(200, answer([hit({ title })])),
      });
      renderApp('/search?q=login');
      await screen.findByRole('link', { name: /Style the login/ });
      await waitFor(() => {
        expect(FakeEventSource.instances).not.toHaveLength(0);
      });
      title = 'Calm the login';
      act(() => {
        FakeEventSource.latest().emit(
          'change',
          { seq: 5, entity, entityId: PROJECT_ID, op: 'update', at: 2 },
          '5',
        );
      });
      expect(await screen.findByRole('link', { name: /Calm the login/ })).toBeInTheDocument();
      expect(searches(api)).toHaveLength(2);
    },
  );

  it('leaves a log search alone', async () => {
    const api = searchServer({
      [`GET ${SEARCH_LOGS}`]: () => json(200, logAnswer({ items: [logHit()] })),
    });
    renderApp('/search?q=login');
    await userEvent.click(await screen.findByRole('button', { name: 'Search the logs' }));
    await screen.findByRole('button', { name: /Line 12/ });
    act(() => {
      FakeEventSource.latest().emit('ready', {}, '1');
    });
    await waitFor(() => {
      expect(searches(api)).toHaveLength(2);
    });
    expect(logSearches(api)).toHaveLength(1);
  });
});

describe('SearchPage logs', () => {
  it('searches the logs only on a click, with the words and run filters', async () => {
    const api = searchServer({
      [`GET ${SEARCH_LOGS}`]: () => json(200, logAnswer({ items: [logHit()] })),
    });
    renderApp(`/search?q=login&project=ARC&status=done,failed&label=ui&since=24h`);
    await screen.findByRole('region', { name: 'Logs' });
    await waitFor(() => {
      expect(searches(api)).toHaveLength(1);
    });
    expect(logSearches(api)).toHaveLength(0);

    await userEvent.click(screen.getByRole('button', { name: 'Search the logs' }));
    const row = await screen.findByRole('button', { name: /Line 12/ });
    const sent = logSearches(api)[0];
    expect(sent?.get('q')).toBe('login');
    expect(sent?.get('projectId')).toBe(PROJECT_ID);
    // a ticket status would pick no run
    expect(sent?.get('status')).toBe('failed');
    expect(sent?.get('label')).toBe('ui');
    expect(sent?.has('before')).toBe(false);
    expect(sent?.has('limit')).toBe(false);
    expect(sent?.has('kinds')).toBe(false);
    expect(within(row).getByText('login', { selector: 'mark' })).toBeInTheDocument();
    expect(within(row).getByText('ARC-0042')).toBeInTheDocument();
    expect(within(row).getByText('Work run')).toBeInTheDocument();
  });

  it('shows why the search stopped and the runs it skipped, and goes on from the cursor', async () => {
    const pages = [
      logAnswer({
        items: [logHit({ seq: 1 }), logHit({ seq: 2 })],
        stoppedBy: 'time',
        skippedRuns: 1,
        before: '1700.run-1',
      }),
      logAnswer({
        items: [logHit({ seq: 3, runId: 'run-2' })],
        stoppedBy: 'bytes',
        skippedRuns: 2,
        before: '1600.run-2',
      }),
      logAnswer({ items: [], stoppedBy: 'done', before: null }),
    ];
    const api = searchServer({
      [`GET ${SEARCH_LOGS}`]: () => json(200, pages.shift() ?? logAnswer()),
    });
    renderApp('/search?q=login');
    await userEvent.click(await screen.findByRole('button', { name: 'Search the logs' }));
    const logs = within(await screen.findByRole('region', { name: 'Logs' }));
    await waitFor(() => {
      expect(logs.getAllByRole('button', { name: /Line/ })).toHaveLength(2);
    });
    expect(logs.getByRole('status')).toHaveTextContent('Stopped after 3 seconds.');
    expect(logs.getByRole('status')).toHaveTextContent('1 run was skipped');

    await userEvent.click(logs.getByRole('button', { name: 'Search further' }));
    await waitFor(() => {
      expect(logs.getAllByRole('button', { name: /Line/ })).toHaveLength(3);
    });
    expect(logSearches(api)[1]?.get('before')).toBe('1700.run-1');
    expect(logs.getByRole('status')).toHaveTextContent('Stopped after reading 64 MiB');
    expect(logs.getByRole('status')).toHaveTextContent('3 runs were skipped');

    await userEvent.click(logs.getByRole('button', { name: 'Search further' }));
    await waitFor(() => {
      expect(logs.getByRole('status')).toHaveTextContent('Looked through the output of every run.');
    });
    expect(logSearches(api)[2]?.get('before')).toBe('1600.run-2');
    // the cursor is gone, so there is nothing to go on from
    expect(logs.queryByRole('button', { name: 'Search further' })).toBeNull();
    expect(logs.getAllByRole('button', { name: /Line/ })).toHaveLength(3);
  });

  it('says when no line holds the words', async () => {
    searchServer({ [`GET ${SEARCH_LOGS}`]: () => json(200, logAnswer()) });
    renderApp('/search?q=login');
    await userEvent.click(await screen.findByRole('button', { name: 'Search the logs' }));
    const logs = within(await screen.findByRole('region', { name: 'Logs' }));
    expect(await logs.findByRole('status')).toHaveTextContent('No line holds every word so far.');
  });

  it('starts over with Search again, and drops the old hits once the words change', async () => {
    const api = searchServer({
      [`GET ${SEARCH_LOGS}`]: () => json(200, logAnswer({ items: [logHit()] })),
    });
    renderApp('/search?q=login');
    await userEvent.click(await screen.findByRole('button', { name: 'Search the logs' }));
    await screen.findByRole('button', { name: /Line 12/ });
    await userEvent.click(screen.getByRole('button', { name: 'Search again' }));
    await waitFor(() => {
      expect(logSearches(api)).toHaveLength(2);
    });
    expect(screen.getAllByRole('button', { name: /Line 12/ })).toHaveLength(1);

    await userEvent.type(field(), ' form{Enter}');
    await waitFor(() => {
      expect(screen.queryByRole('button', { name: /Line 12/ })).toBeNull();
    });
    expect(screen.getByRole('button', { name: 'Search the logs' })).toBeInTheDocument();
    expect(logSearches(api)).toHaveLength(2);
  });

  it('ignores an answer to words that changed meanwhile', async () => {
    let release: (() => void) | null = null;
    searchServer({
      [`GET ${SEARCH_LOGS}`]: () =>
        new Promise<Response>((resolve) => {
          release = () => {
            resolve(json(200, logAnswer({ items: [logHit()] })));
          };
        }),
    });
    renderApp('/search?q=login');
    await userEvent.click(await screen.findByRole('button', { name: 'Search the logs' }));
    await waitFor(() => {
      expect(release).not.toBeNull();
    });
    await userEvent.type(field(), ' form{Enter}');
    act(() => {
      release?.();
    });
    await new Promise((resolve) => setTimeout(resolve, 20));
    expect(screen.queryByRole('button', { name: /Line 12/ })).toBeNull();
    expect(screen.getByRole('button', { name: 'Search the logs' })).toBeEnabled();
  });

  it('shows the refusal of a log search', async () => {
    searchServer({
      [`GET ${SEARCH_LOGS}`]: () => problem(422, 'search-query-invalid', 'bad words'),
    });
    renderApp('/search?q=login');
    await userEvent.click(await screen.findByRole('button', { name: 'Search the logs' }));
    const logs = within(await screen.findByRole('region', { name: 'Logs' }));
    expect(await logs.findByText(/cannot be searched/)).toBeInTheDocument();
    expect(logs.getByRole('button', { name: 'Search the logs' })).toBeEnabled();
  });

  it('shows the run of a log hit in a dialog', async () => {
    searchServer({
      [`GET ${SEARCH_LOGS}`]: () => json(200, logAnswer({ items: [logHit()] })),
      [`GET /api/v1/runs/${RUN_ID}`]: () => json(200, runDetail({ id: RUN_ID })),
      [`GET /api/v1/runs/${RUN_ID}/log`]: () => json(200, logPage([])),
    });
    renderApp('/search?q=login');
    await userEvent.click(await screen.findByRole('button', { name: 'Search the logs' }));
    await userEvent.click(await screen.findByRole('button', { name: /Line 12/ }));
    expect(await screen.findByRole('dialog', { name: 'Run of ARC-0042' })).toBeInTheDocument();
  });
});
