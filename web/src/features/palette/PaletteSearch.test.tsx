import { screen, waitFor, within } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { board, boardServer, entry, ticket } from '../../test/boardServer';
import { configView, statusDto } from '../../test/dispatcherFixture';
import { json, problem } from '../../test/fakeApi';
import { mockMatchMedia } from '../../test/matchMedia';
import { renderApp } from '../../test/renderApp';
import type { Ticket } from '../tickets/queries';
import { RECENT_STORAGE_KEY, loadRecents, recordRecent } from './recents';

const OTHER_BOARD = '0190a0b0-0000-7000-8000-0000000000b9';

function server(change: Partial<Ticket> = {}) {
  const result = boardServer({
    boards: [board(), board({ id: OTHER_BOARD, name: 'Side' })],
    entries: [
      entry(
        ticket({
          number: 42,
          title: 'Style the login',
          description: 'First line\n\nSecond line',
          acceptance: 'Looks right',
          ...change,
        }),
      ),
      entry(ticket({ number: 8, title: 'Price list', boardId: OTHER_BOARD, priority: 'urgent' })),
    ],
  });
  result.api.set('GET /api/v1/dispatcher', () => json(200, statusDto()));
  result.api.set('GET /api/v1/dispatcher/config', () => json(200, configView()));
  result.api.set('GET /api/v1/me/inbox', () =>
    json(200, {
      items: [],
      counts: { merge: 0, setup: 0, question: 0, accept: 0, blocked: 0, planning: 0, note: 0 },
      total: 0,
      orderVersion: 1,
    }),
  );
  result.api.set('GET /api/v1/runs', () => json(200, { items: [] }));
  return result;
}

function field() {
  return screen.getByRole('combobox', { name: 'Search boards, tickets, settings and actions' });
}

function results() {
  return within(screen.getByRole('listbox', { name: 'Results' }));
}

function optionNames() {
  return results()
    .getAllByRole('option')
    .map((option) => option.getAttribute('aria-label'));
}

async function open() {
  await userEvent.keyboard('{Control>}k{/Control}');
  expect(screen.getByRole('dialog', { name: 'Search and commands' })).toBeInTheDocument();
}

beforeEach(() => {
  vi.spyOn(navigator, 'userAgent', 'get').mockReturnValue('Mozilla/5.0 (Windows NT 10.0)');
});

describe('palette recents', () => {
  it('lists the pages and tickets opened, newest first, above the actions', async () => {
    server();
    renderApp('/inbox');
    await screen.findByRole('link', { name: 'Inbox' });
    await userEvent.click(screen.getByRole('link', { name: 'Dashboard' }));
    await open();
    const recent = results().getByRole('group', { name: 'Recent' });
    expect(
      within(recent)
        .getAllByRole('option')
        .map((o) => o.textContent),
    ).toEqual(['DashboardPage', 'InboxPage']);
    const groups = results().getAllByRole('group');
    expect(groups[0]).toBe(recent);
  });

  it('records the ticket of the panel with its title', async () => {
    server();
    renderApp('/board?ticket=ARC-0042');
    await screen.findByRole('textbox', { name: 'Title' });
    await waitFor(() => {
      expect(loadRecents()[0]).toEqual({
        kind: 'ticket',
        key: 'ARC-0042',
        title: 'Style the login',
      });
    });
  });

  it('shows no recents once a word is typed', async () => {
    server();
    renderApp('/inbox');
    await screen.findByRole('link', { name: 'Inbox' });
    await open();
    await userEvent.type(field(), 'settings');
    expect(results().queryByRole('group', { name: 'Recent' })).toBeNull();
  });

  it('works while the storage fails', async () => {
    server();
    vi.spyOn(Storage.prototype, 'getItem').mockImplementation(() => {
      throw new Error('blocked');
    });
    vi.spyOn(Storage.prototype, 'setItem').mockImplementation(() => {
      throw new Error('blocked');
    });
    renderApp('/inbox');
    await screen.findByRole('link', { name: 'Inbox' });
    await open();
    expect(results().queryByRole('group', { name: 'Recent' })).toBeNull();
    expect(results().getByRole('group', { name: 'Actions' })).toBeInTheDocument();
  });
});

describe('recents storage', () => {
  it('keeps the six newest, each once', () => {
    for (let at = 0; at < 8; at++) {
      recordRecent({ kind: 'ticket', key: `ARC-000${String(at)}`, title: `T${String(at)}` });
    }
    recordRecent({ kind: 'ticket', key: 'ARC-0005', title: 'T5' });
    expect(loadRecents().map((item) => (item.kind === 'ticket' ? item.key : ''))).toEqual([
      'ARC-0005',
      'ARC-0007',
      'ARC-0006',
      'ARC-0004',
      'ARC-0003',
      'ARC-0002',
    ]);
  });

  it('ignores stored text that is not a list of recents', () => {
    window.localStorage.setItem(RECENT_STORAGE_KEY, '{"kind":"page"}');
    expect(loadRecents()).toEqual([]);
    window.localStorage.setItem(RECENT_STORAGE_KEY, 'not json');
    expect(loadRecents()).toEqual([]);
    window.localStorage.setItem(RECENT_STORAGE_KEY, '[1,{"kind":"page","path":"/a","label":"A"}]');
    expect(loadRecents()).toEqual([{ kind: 'page', path: '/a', label: 'A' }]);
  });
});

describe('palette search', () => {
  it('finds a ticket by its number alone and by a fuzzy title', async () => {
    server();
    renderApp('/inbox');
    await screen.findByRole('link', { name: 'Inbox' });
    await open();
    await userEvent.type(field(), '42');
    await results().findByRole('option', { name: /ARC-0042/ });
    expect(optionNames()[0]).toMatch(/Style the login ARC-0042/);
    await userEvent.clear(field());
    await userEvent.type(field(), 'stl');
    expect(await results().findByRole('option', { name: /ARC-0042/ })).toBeInTheDocument();
  });

  it('shows the scope of a `>` prefix as a chip and keeps to commands', async () => {
    server();
    renderApp('/inbox');
    await screen.findByRole('link', { name: 'Inbox' });
    await open();
    await userEvent.type(field(), '>');
    expect(field()).toHaveValue('');
    expect(document.querySelector('.palette-scope')).toHaveTextContent('Commands');
    expect(results().getByRole('group', { name: 'Actions' })).toBeInTheDocument();
    expect(results().queryByRole('group', { name: 'Settings' })).toBeNull();
    expect(results().queryByRole('group', { name: 'Pages' })).toBeNull();
  });

  it('keeps to tickets after `#` and removes the scope on Backspace in an empty field', async () => {
    const { api } = server();
    renderApp('/inbox');
    await screen.findByRole('link', { name: 'Inbox' });
    await open();
    await userEvent.type(field(), '#');
    expect(document.querySelector('.palette-scope')).toHaveTextContent('Tickets');
    await results().findByRole('option', { name: /ARC-0008/ });
    expect(api.requests('GET /api/v1/cards').length).toBeGreaterThan(0);
    expect(
      results()
        .getAllByRole('group')
        .map((group) => group.getAttribute('aria-label')),
    ).toEqual(['Tickets']);
    await userEvent.type(field(), 'price');
    expect(results().getAllByRole('option')).toHaveLength(1);
    await userEvent.keyboard('{Backspace}{Backspace}{Backspace}{Backspace}{Backspace}');
    expect(document.querySelector('.palette-scope')).not.toBeNull();
    await userEvent.keyboard('{Backspace}');
    expect(document.querySelector('.palette-scope')).toBeNull();
    expect(results().getByRole('group', { name: 'Settings' })).toBeInTheDocument();
  });
});

describe('palette ticket actions', () => {
  it('offers This ticket first while a ticket is open', async () => {
    server();
    renderApp('/board?ticket=ARC-0042');
    await screen.findByRole('textbox', { name: 'Title' });
    await open();
    const groups = results().getAllByRole('group');
    expect(groups[0]).toHaveAccessibleName('This ticket');
    const own = within(groups[0] ?? document.body)
      .getAllByRole('option')
      .map((option) => option.getAttribute('aria-label'));
    expect(own).toContain('Move to In progress ARC-0042');
    expect(own).toContain('Set priority to High ARC-0042');
    expect(own).toContain('Copy ticket ID ARC-0042');
    expect(own).toContain('Start planning ARC-0042');
  });

  it('leads a planning start that was refused to its fix from the toast', async () => {
    const { api } = server();
    api.set('POST /api/v1/tickets/ARC-0042/plan-runs', () =>
      problem(422, 'plan-no-repo', 'ARC-0042 is not on a board'),
    );
    const { router } = renderApp('/board?ticket=ARC-0042');
    await screen.findByRole('textbox', { name: 'Title' });
    await open();
    await userEvent.type(field(), 'start planning');
    await userEvent.click(await results().findByRole('option', { name: /Start planning/ }));
    await userEvent.click(await screen.findByRole('button', { name: 'Link a repository' }));
    expect(router.state.location.pathname).toBe('/board');
    expect(await screen.findByRole('dialog', { name: 'Repository of Main' })).toBeVisible();
  });

  it('shows the reason and the fix of a move that was refused', async () => {
    const { api } = server();
    api.set('POST /api/v1/tickets/ARC-0042/move', () =>
      problem(422, 'plan-no-repo', 'ARC-0042 is not on a board'),
    );
    renderApp('/board?ticket=ARC-0042');
    await screen.findByRole('textbox', { name: 'Title' });
    await open();
    await userEvent.type(field(), 'move in planning');
    await userEvent.click(await results().findByRole('option', { name: /Move to In planning/ }));
    expect(await screen.findByRole('button', { name: 'Link a repository' })).toBeVisible();
    expect(screen.getByText(/Set the repository of the board of this ticket/)).toBeVisible();
  });

  it('keeps no choice open after a move met a newer version, so the next one goes out', async () => {
    const { api } = server();
    let calls = 0;
    api.set('POST /api/v1/tickets/ARC-0042/move', () => {
      calls += 1;
      return calls === 1
        ? problem(409, 'version-conflict', 'the ticket changed')
        : json(200, { ticket: ticket({ number: 42, status: 'planned', column: 'planned' }) });
    });
    renderApp('/board?ticket=ARC-0042');
    await screen.findByRole('textbox', { name: 'Title' });
    await open();
    await userEvent.type(field(), 'move planned');
    await userEvent.click(await results().findByRole('option', { name: /Move to Planned/ }));
    expect(await screen.findByText(/This ticket changed in the meantime/)).toBeVisible();

    await open();
    await userEvent.type(field(), 'move planned');
    await userEvent.click(await results().findByRole('option', { name: /Move to Planned/ }));
    await waitFor(() => {
      expect(api.requests('POST /api/v1/tickets/ARC-0042/move')).toHaveLength(2);
    });
    expect(screen.queryByText('Resolve the conflict first.')).toBeNull();
  });

  it('offers none without an open ticket', async () => {
    server();
    renderApp('/board');
    await screen.findByRole('link', { name: 'Inbox' });
    await open();
    expect(results().queryByRole('group', { name: 'This ticket' })).toBeNull();
  });

  it('moves the ticket through the move route and says the run started, with no Undo', async () => {
    const { api } = server();
    renderApp('/board?ticket=ARC-0042');
    await screen.findByRole('textbox', { name: 'Title' });
    await open();
    await userEvent.type(field(), 'move in progress');
    await userEvent.click(await results().findByRole('option', { name: /Move to In progress/ }));
    await waitFor(() => {
      expect(api.requests('POST /api/v1/tickets/ARC-0042/move')).toHaveLength(1);
    });
    expect(await api.requests('POST /api/v1/tickets/ARC-0042/move')[0]?.json()).toMatchObject({
      status: 'in-progress',
      version: 1,
    });
    expect(
      await screen.findByText('ARC-0042 moved to In progress; the work run started'),
    ).toBeInTheDocument();
    expect(screen.queryByRole('button', { name: 'Undo' })).toBeNull();
  });

  it('offers no Undo when the ticket leaves a run column', async () => {
    server({ status: 'in-progress', column: 'in-progress' });
    renderApp('/board?ticket=ARC-0042');
    await screen.findByRole('textbox', { name: 'Title' });
    await open();
    await userEvent.type(field(), 'move planned');
    await userEvent.click(await results().findByRole('option', { name: /Move to Planned/ }));
    expect(await screen.findByText('ARC-0042 moved to Planned')).toBeInTheDocument();
    expect(screen.queryByRole('button', { name: 'Undo' })).toBeNull();
  });

  it('moves the ticket to a column that starts no run with Undo', async () => {
    const { api } = server();
    renderApp('/board?ticket=ARC-0042');
    await screen.findByRole('textbox', { name: 'Title' });
    await open();
    await userEvent.type(field(), 'move planned');
    await userEvent.click(await results().findByRole('option', { name: /Move to Planned/ }));
    expect(await screen.findByText('ARC-0042 moved to Planned')).toBeInTheDocument();
    await userEvent.click(screen.getByRole('button', { name: 'Undo' }));
    await waitFor(() => {
      expect(api.requests('POST /api/v1/tickets/ARC-0042/move')).toHaveLength(2);
    });
    expect(await api.requests('POST /api/v1/tickets/ARC-0042/move')[1]?.json()).toMatchObject({
      status: 'backlog',
    });
  });

  it('sets the priority through the panel save and copies the ticket ID', async () => {
    const { api } = server();
    const write = vi.fn(() => Promise.resolve());
    Object.defineProperty(navigator, 'clipboard', {
      value: { writeText: write },
      configurable: true,
    });
    renderApp('/board?ticket=ARC-0042');
    await screen.findByRole('textbox', { name: 'Title' });
    await open();
    await userEvent.type(field(), 'priority urgent');
    await userEvent.click(await results().findByRole('option', { name: /Set priority to Urgent/ }));
    expect(await screen.findByText('ARC-0042 priority set to Urgent')).toBeInTheDocument();
    expect(api.requests('PATCH /api/v1/tickets/ARC-0042')).toHaveLength(1);

    await open();
    await userEvent.type(field(), 'copy');
    await userEvent.keyboard('{Enter}');
    expect(write).toHaveBeenCalledWith('ARC-0042');
    expect(await screen.findByText('Copied ARC-0042')).toBeInTheDocument();
  });
});

describe('palette ticket preview', () => {
  it('shows the highlighted ticket beside the list on a wide screen', async () => {
    const { api } = server();
    mockMatchMedia(true);
    renderApp('/inbox');
    await screen.findByRole('link', { name: 'Inbox' });
    await open();
    await userEvent.type(field(), 'login');
    await results().findByRole('option', { name: /ARC-0042/ });
    const preview = await screen.findByRole('complementary', { name: 'Ticket preview' });
    await within(preview).findByText('Style the login');
    expect(preview).toHaveTextContent('ARC-0042');
    expect(preview).toHaveTextContent('Backlog');
    expect(preview).toHaveTextContent('Normal');
    expect(preview).toHaveTextContent('First line');
    expect(preview).toHaveTextContent('Second line');
    expect(api.requests('GET /api/v1/tickets/ARC-0042')).toHaveLength(1);
  });

  it('is left out on a narrow screen', async () => {
    const { api } = server();
    mockMatchMedia(false);
    renderApp('/inbox');
    await screen.findByRole('link', { name: 'Inbox' });
    await open();
    await userEvent.type(field(), 'login');
    await results().findByRole('option', { name: /ARC-0042/ });
    expect(screen.queryByRole('complementary', { name: 'Ticket preview' })).toBeNull();
    expect(api.requests('GET /api/v1/tickets/ARC-0042')).toHaveLength(0);
  });
});

describe('palette group order', () => {
  it('puts the best match first, so Enter opens a ticket that beats every action', async () => {
    server();
    const { router } = renderApp('/inbox');
    await screen.findByRole('link', { name: 'Inbox' });
    await open();
    await userEvent.type(field(), 'ARC-0042');
    await results().findByRole('option', { name: /ARC-0042/ });
    expect(results().getAllByRole('group')[0]).toHaveAccessibleName('Tickets');
    await userEvent.keyboard('{Enter}');
    await waitFor(() => {
      expect(router.state.location.search).toBe('?ticket=ARC-0042');
    });
  });
});
