import { focusManager } from '@tanstack/react-query';
import { act, screen, waitFor, within } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { describe, expect, it, vi } from 'vitest';
import { BOARD_ID, board, boardServer, cardOf, entry, ticket } from '../../test/boardServer';
import { chooseBoard } from '../../test/boardPick';
import { choose } from '../../test/select';
import { FakeEventSource } from '../../test/eventSource';
import { statusDto } from '../../test/dispatcherFixture';
import { json, problem } from '../../test/fakeApi';
import { gate } from '../../test/gate';
import { knownValueRoutes, optionNames } from '../../test/knownValues';
import { renderApp } from '../../test/renderApp';
import { boardKeys, type Board } from '../boards/queries';
import { ticketKeys } from '../tickets/queries';
import { BOARD_STORAGE_KEY } from './boardChoice';
import { NEW_WITHOUT_BOARDS_NOTICE, NO_BOARD_NOTICE } from './BoardPage';
import { chooseBoardId } from './useBoardChoice';

const OTHER_BOARD = '0190a0b0-0000-7000-8000-0000000000b2';
const OTHER_PROJECT = '0190a0b0-0000-7000-8000-000000000002';

function column(name: string) {
  return screen.findByRole('region', { name });
}

function dialog() {
  return within(screen.getByRole('dialog', { name: /New ticket/ }));
}

describe('BoardPage', () => {
  it('shows the dispatcher indicator and follows its live changes', async () => {
    const server = boardServer();
    let state: 'idle' | 'paused' = 'idle';
    server.api.set('GET /api/v1/dispatcher', () => json(200, statusDto({ state })));
    renderApp('/board');

    expect(await screen.findByRole('button', { name: 'Dispatcher: Idle' })).toBeInTheDocument();
    state = 'paused';
    act(() => {
      FakeEventSource.latest().emit(
        'change',
        { seq: 1, entity: 'dispatcher-state', entityId: 'x', op: 'update', at: 1 },
        '1',
      );
    });
    expect(await screen.findByRole('button', { name: 'Dispatcher: Paused' })).toBeInTheDocument();
  });

  it('names the page Board while no board is chosen', async () => {
    boardServer({ boards: [], entries: [] });
    renderApp('/board');
    await screen.findByRole('heading', { name: 'No board yet' });
    expect(screen.getByRole('heading', { level: 1, name: /^Board$/ })).toHaveTextContent(/^Board$/);
  });

  it('names the page by the project key of the chosen board', async () => {
    boardServer({ entries: [entry(ticket())] });
    renderApp('/board');
    const title = await screen.findByRole('heading', { level: 1, name: 'ARC board' });
    expect(title).toHaveTextContent('ARC');
  });

  it('changes the key when a board of another project is chosen', async () => {
    const other = board({
      id: OTHER_BOARD,
      projectId: OTHER_PROJECT,
      projectKey: 'OPS',
      name: 'Ops',
    });
    boardServer({ boards: [board(), other], entries: [entry(ticket())] });
    renderApp('/board');
    await screen.findByRole('heading', { level: 1, name: 'ARC board' });
    await chooseBoard(screen.getByRole('button', { name: 'Board' }), 'Ops');
    expect(await screen.findByRole('heading', { level: 1, name: 'OPS board' })).toBeInTheDocument();
  });

  it('follows a board chosen elsewhere, like the switcher of a theme shell', async () => {
    const other = board({
      id: OTHER_BOARD,
      projectId: OTHER_PROJECT,
      projectKey: 'OPS',
      name: 'Ops',
    });
    boardServer({ boards: [board(), other], entries: [entry(ticket())] });
    renderApp('/board');
    expect(await screen.findByRole('button', { name: 'Board' })).toHaveTextContent('Main');
    act(() => {
      chooseBoardId(OTHER_BOARD);
    });
    await waitFor(() => {
      expect(screen.getByRole('button', { name: 'Board' })).toHaveTextContent('Ops');
    });
  });

  it('closes the dialog of the old board when another board is chosen', async () => {
    const other = board({
      id: OTHER_BOARD,
      projectId: OTHER_PROJECT,
      projectKey: 'OPS',
      name: 'Ops',
    });
    boardServer({ boards: [board(), other], entries: [entry(ticket())] });
    renderApp('/board?ticket=ARC-0001');
    expect(await screen.findByRole('button', { name: 'Board' })).toHaveTextContent('Main');
    await userEvent.click(screen.getByRole('button', { name: 'New ticket' }));
    expect(screen.getByRole('dialog', { name: /New ticket/ })).toBeInTheDocument();
    act(() => {
      chooseBoardId(OTHER_BOARD);
    });
    await waitFor(() => {
      expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
    });
    expect(screen.getByRole('button', { name: 'Board' })).toHaveTextContent('Ops');
  });

  it('shows the eight columns with the cards of each', async () => {
    boardServer({
      entries: [
        entry(
          ticket({
            title: 'Show the board',
            priority: 'high',
            labels: ['web', 'ui'],
            assignee: 'ben',
            needsPlanning: true,
            stepsDone: 1,
            stepsTotal: 3,
          }),
        ),
        entry(
          ticket({
            number: 2,
            title: 'Open a ticket',
            column: 'waiting',
            waiting: true,
            dependsOn: ['ARC-0001'],
            dependsOpen: ['ARC-0001'],
          }),
        ),
        entry(
          ticket({ number: 3, title: 'Plan it', status: 'in-progress', column: 'in-progress' }),
        ),
      ],
    });
    renderApp('/board');

    const backlog = await column('Backlog');
    const regions = screen
      .getAllByRole('region')
      .map((region) => region.getAttribute('aria-label'));
    expect(regions).toEqual([
      'Backlog',
      'Waiting',
      'In planning',
      'Planned',
      'In progress',
      'Blocked',
      'Done',
      'Not needed',
    ]);
    expect(await within(backlog).findByText('Show the board')).toBeInTheDocument();
    expect(within(backlog).getByText('ARC-0001')).toBeInTheDocument();
    expect(within(backlog).getByText('High')).toBeInTheDocument();
    expect(within(backlog).getByText('@ben')).toBeInTheDocument();
    expect(within(backlog).getByText('Needs planning')).toBeInTheDocument();
    expect(within(backlog).getByText('web')).toBeInTheDocument();
    expect(within(backlog).getByText('1/3 steps')).toBeInTheDocument();
    expect(within(backlog).getByRole('progressbar', { name: 'Steps done' })).toHaveAttribute(
      'aria-valuenow',
      '1',
    );

    const waiting = await column('Waiting');
    expect(within(waiting).getByText('Open a ticket')).toBeInTheDocument();
    expect(within(waiting).getByText('waits on ARC-0001')).toBeInTheDocument();
    expect(within(await column('In progress')).getByText('Plan it')).toBeInTheDocument();
    expect(within(await column('Done')).getByText('No tickets')).toBeInTheDocument();
  });

  it('shows review as the leading status when other flags compete', async () => {
    boardServer({
      entries: [
        entry(
          ticket({
            status: 'blocked',
            column: 'blocked',
            blockedReason: 'Human Interaction: review before merge',
            needsPlanning: true,
            waiting: true,
            dependsOpen: ['ARC-0002'],
          }),
        ),
      ],
    });
    renderApp('/board');
    const blocked = within(await column('Blocked'));
    const card = await blocked.findByRole('button', { name: 'ARC-0001 Show the board' });
    expect(within(card).getByText('Review needed')).toBeInTheDocument();
    expect(within(card).queryByText('Blocked')).not.toBeInTheDocument();
    expect(within(card).queryByText('Needs planning')).not.toBeInTheDocument();
    expect(within(card).queryByText('waits on ARC-0002')).not.toBeInTheDocument();
  });

  it('shows an empty state without boards', async () => {
    boardServer({ boards: [], entries: [] });
    renderApp('/board');
    expect(await screen.findByText('No board yet')).toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'New ticket' })).toBeDisabled();
  });

  it('offers a retry after the tickets failed to load', async () => {
    const { api } = boardServer({ entries: [entry(ticket({ title: 'Back again' }))] });
    let failing = true;
    api.set('GET /api/v1/cards', () =>
      failing
        ? json(500, { title: 'broken' })
        : json(200, { items: [cardOf(ticket({ title: 'Back again' }))] }),
    );
    renderApp('/board');
    expect(await screen.findByText('Could not load the tickets.')).toBeInTheDocument();
    failing = false;
    await userEvent.click(screen.getByRole('button', { name: 'Try again' }));
    expect(await screen.findByText('Back again')).toBeInTheDocument();
    expect(screen.queryByText('Could not load the tickets.')).toBeNull();
  });

  it('tries the failed tickets again when the window gets the focus back', async () => {
    const { api } = boardServer({ entries: [entry(ticket({ title: 'Back again' }))] });
    let failing = true;
    api.set('GET /api/v1/cards', () =>
      failing
        ? json(500, { title: 'broken' })
        : json(200, { items: [cardOf(ticket({ title: 'Back again' }))] }),
    );
    renderApp('/board');
    expect(await screen.findByText('Could not load the tickets.')).toBeInTheDocument();
    failing = false;
    act(() => {
      focusManager.setFocused(false);
      focusManager.setFocused(true);
    });
    expect(await screen.findByText('Back again')).toBeInTheDocument();
    expect(screen.queryByText('Could not load the tickets.')).toBeNull();
  });

  it('keeps the focus on the board after Try again brings the tickets', async () => {
    const { api } = boardServer({ entries: [entry(ticket({ title: 'Back again' }))] });
    let failing = true;
    api.set('GET /api/v1/cards', () =>
      failing
        ? json(500, { title: 'broken' })
        : json(200, { items: [cardOf(ticket({ title: 'Back again' }))] }),
    );
    renderApp('/board');
    await screen.findByText('Could not load the tickets.');
    failing = false;
    await userEvent.click(screen.getByRole('button', { name: 'Try again' }));
    await screen.findByText('Back again');
    const tickets = screen.getByRole('group', { name: 'Tickets' });
    expect(tickets).toHaveFocus();
    await userEvent.tab();
    expect(tickets).not.toHaveAttribute('tabindex');
  });

  it('puts the focus on Clear filters when the retried tickets match no filter', async () => {
    const { api } = boardServer({ entries: [entry(ticket({ title: 'Back again' }))] });
    let failing = true;
    api.set('GET /api/v1/cards', () =>
      failing
        ? json(500, { title: 'broken' })
        : json(200, { items: [cardOf(ticket({ title: 'Back again' }))] }),
    );
    renderApp('/board?q=zzz');
    await screen.findByText('Could not load the tickets.');
    failing = false;
    await userEvent.click(screen.getByRole('button', { name: 'Try again' }));
    await screen.findByText('No tickets match these filters');
    expect(screen.getByRole('button', { name: 'Clear filters' })).toHaveFocus();
  });

  it('keeps the focus on Try again when the retry fails too', async () => {
    const { api } = boardServer({ entries: [entry(ticket())] });
    const answer = gate();
    let held = false;
    api.set('GET /api/v1/cards', async () => {
      if (held) await answer.opened;
      return json(500, { title: 'broken' });
    });
    renderApp('/board');
    await screen.findByText('Could not load the tickets.');
    held = true;
    await userEvent.click(screen.getByRole('button', { name: 'Try again' }));
    expect(await screen.findByText('Loading tickets')).toBeInTheDocument();
    answer.open();
    await waitFor(() => {
      expect(screen.getByRole('button', { name: 'Try again' })).toHaveFocus();
    });
  });

  it('remembers the chosen board', async () => {
    const other = board({
      id: OTHER_BOARD,
      projectId: OTHER_PROJECT,
      projectKey: 'NX',
      name: 'Nexus',
    });
    const { api } = boardServer({
      boards: [board(), other],
      entries: [
        entry(ticket()),
        entry(ticket({ number: 2, key: 'NX-0001', boardId: OTHER_BOARD, title: 'Elsewhere' })),
      ],
    });
    const view = renderApp('/board');
    const picker = await screen.findByRole('button', { name: 'Board' });
    expect(await screen.findByText('Show the board')).toBeInTheDocument();

    await chooseBoard(picker, 'Nexus');
    expect(await screen.findByText('Elsewhere')).toBeInTheDocument();
    expect(screen.queryByText('Show the board')).not.toBeInTheDocument();
    expect(window.localStorage.getItem(BOARD_STORAGE_KEY)).toBe(OTHER_BOARD);
    const lists = api.requests('GET /api/v1/cards');
    expect(new URL(lists.at(-1)?.url ?? '').searchParams.get('boardId')).toBe(OTHER_BOARD);

    view.unmount();
    renderApp('/board');
    expect(await screen.findByText('Elsewhere')).toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Board' })).toHaveTextContent('Nexus');
  });

  it('opens the board and the notes dialog an inbox link names, then clears the address', async () => {
    const other = board({
      id: OTHER_BOARD,
      projectId: OTHER_PROJECT,
      projectKey: 'NX',
      name: 'Nexus',
    });
    boardServer({ boards: [board(), other], entries: [entry(ticket())] });
    renderApp(`/board?board=${OTHER_BOARD}&notes=1`);
    expect(await screen.findByRole('dialog', { name: 'Notes on Nexus' })).toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Board' })).toHaveTextContent('Nexus');
    expect(window.localStorage.getItem(BOARD_STORAGE_KEY)).toBe(OTHER_BOARD);
    await userEvent.click(screen.getByRole('button', { name: 'Close notes' }));
    expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
  });

  it('opens the new ticket dialog the tray asks for, also on a board already shown', async () => {
    boardServer({ entries: [entry(ticket())] });
    const { router } = renderApp('/board', { history: 'browser' });
    expect(await screen.findByText('Show the board')).toBeInTheDocument();
    expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
    await act(() => router.navigate('/board?new=1'));
    expect(await screen.findByRole('dialog', { name: /New ticket/ })).toBeInTheDocument();
    await waitFor(() => {
      expect(window.location.search).toBe('');
    });
    expect(window.location.pathname).toBe('/board');
  });

  it('opens the notes, the new board dialog and the dispatcher overview by link on a shown board', async () => {
    const { api } = boardServer({ entries: [entry(ticket())] });
    api.set('GET /api/v1/dispatcher', () => json(200, statusDto()));
    api.set('GET /api/v1/projects', () => json(200, { items: [] }));
    const { router } = renderApp('/board', { history: 'browser' });
    expect(await screen.findByText('Show the board')).toBeInTheDocument();

    await act(() => router.navigate('/board?notes=1'));
    expect(await screen.findByRole('dialog', { name: 'Notes on Main' })).toBeInTheDocument();
    await userEvent.click(screen.getByRole('button', { name: 'Close notes' }));

    await act(() => router.navigate('/board?newBoard=1'));
    const created = await screen.findByRole('dialog', { name: 'New board' });
    await userEvent.click(within(created).getByRole('button', { name: 'Cancel' }));

    await act(() => router.navigate('/board?overview=1'));
    expect(await screen.findByRole('dialog', { name: /^Dispatcher$/ })).toBeInTheDocument();
    await waitFor(() => {
      expect(window.location.search).toBe('');
    });
  });

  it('opens the repository dialog of the board a link names, once, and drops the link', async () => {
    boardServer({
      boards: [board(), board({ id: OTHER_BOARD, name: 'Side' })],
      entries: [entry(ticket())],
    });
    renderApp(`/board?board=${OTHER_BOARD}&repository=1`, { history: 'browser' });
    const repository = await screen.findByRole('dialog', { name: 'Repository of Side' });
    await waitFor(() => {
      expect(window.location.search).toBe('');
    });
    await userEvent.click(within(repository).getByRole('button', { name: 'Cancel' }));
    expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
    expect(window.location.search).toBe('');
  });

  it('opens the repository dialog of the shown board by link on a page already open', async () => {
    boardServer({ entries: [entry(ticket())] });
    const { router } = renderApp('/board', { history: 'browser' });
    expect(await screen.findByText('Show the board')).toBeInTheDocument();
    expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
    await act(() => router.navigate('/board?repository=1'));
    expect(await screen.findByRole('dialog', { name: 'Repository of Main' })).toBeInTheDocument();
    await waitFor(() => {
      expect(window.location.search).toBe('');
    });
  });

  it('only drops the repository link while there is no board', async () => {
    boardServer({ boards: [] });
    renderApp('/board?repository=1', { history: 'browser' });
    expect(await screen.findByText('No board yet')).toBeInTheDocument();
    await waitFor(() => {
      expect(window.location.search).toBe('');
    });
    expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
  });

  it('keeps a linked dialog closed while the address still holds the link', async () => {
    boardServer({ entries: [entry(ticket())] });
    const { router } = renderApp('/board');
    expect(await screen.findByText('Show the board')).toBeInTheDocument();
    const go = router.navigate.bind(router);
    // the page clears the address through the router; hold that back
    const held = gate();
    vi.spyOn(router, 'navigate').mockImplementation(async (...args: Parameters<typeof go>) => {
      await held.opened;
      await go(...args);
    });
    await act(() => go('/board?notes=1'));
    await userEvent.click(await screen.findByRole('button', { name: 'Close notes' }));
    expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
    expect(router.state.location.search).toBe('?notes=1');
    held.open();
    await waitFor(() => {
      expect(router.state.location.search).toBe('');
    });
    expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
  });

  it('opens the new ticket dialog from the address of a fresh page', async () => {
    boardServer({ entries: [entry(ticket())] });
    renderApp('/board?new=1');
    expect(await screen.findByRole('dialog', { name: /New ticket/ })).toBeInTheDocument();
  });

  it('says a ticket needs a board and opens no dialog later by itself', async () => {
    const boards: Board[] = [];
    const { api } = boardServer({ boards, entries: [] });
    const { queryClient } = renderApp('/board?new=1', { history: 'browser' });
    expect(await screen.findByText(NO_BOARD_NOTICE)).toBeInTheDocument();
    await waitFor(() => {
      expect(window.location.search).toBe('');
    });
    // a board appears afterwards
    api.set('GET /api/v1/boards', () => json(200, { items: [board()] }));
    await act(() => queryClient.invalidateQueries({ queryKey: boardKeys.all }));
    expect(await screen.findByRole('button', { name: 'Board' })).toBeInTheDocument();
    expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
  });

  it('says why no new ticket started when the boards cannot be loaded', async () => {
    const { api } = boardServer({ entries: [] });
    api.set('GET /api/v1/boards', () => json(500, { title: 'broken' }));
    renderApp('/board?new=1', { history: 'browser' });
    expect(await screen.findByText(NEW_WITHOUT_BOARDS_NOTICE)).toBeInTheDocument();
    await waitFor(() => {
      expect(window.location.search).toBe('');
    });
    expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
  });

  it('creates a ticket with the fields of the dialog', async () => {
    const { api } = boardServer();
    renderApp('/board');
    await screen.findByText('Show the board');
    await userEvent.click(screen.getByRole('button', { name: 'New ticket' }));

    const form = dialog();
    expect(form.getByRole('textbox', { name: 'Title' })).toHaveFocus();
    await userEvent.type(form.getByRole('textbox', { name: 'Title' }), 'Add tickets');
    await userEvent.type(form.getByRole('textbox', { name: 'Description' }), 'From the board');
    await choose(form.getByRole('combobox', { name: 'Priority' }), 'Urgent');
    await userEvent.type(form.getByRole('combobox', { name: 'Labels' }), 'web, ui');
    const depends = within(form.getByRole('group', { name: 'Depends on' }));
    await userEvent.click(depends.getByRole('button', { name: '+ Dependency' }));
    await userEvent.type(depends.getByRole('combobox', { name: 'Find a dependency' }), 'arc-1');
    await depends.findByRole('option', { name: /ARC-0001/ });
    await userEvent.keyboard('{Enter}');
    expect(depends.getByRole('button', { name: 'Remove ARC-0001' })).toBeInTheDocument();
    await userEvent.type(form.getByRole('textbox', { name: 'Acceptance' }), 'It shows up');
    await userEvent.click(form.getByRole('checkbox', { name: 'Needs planning' }));
    await userEvent.click(form.getByRole('button', { name: 'Create' }));

    expect(await screen.findByText('ARC-0002 created.')).toHaveAttribute('role', 'status');
    expect(screen.queryByRole('dialog', { name: /New ticket/ })).not.toBeInTheDocument();
    expect(await within(await column('Backlog')).findByText('Add tickets')).toBeInTheDocument();
    const [request] = api.requests(
      `POST /api/v1/projects/${board().projectId}/boards/${BOARD_ID}/tickets`,
    );
    expect(await request?.clone().json()).toEqual({
      title: 'Add tickets',
      description: 'From the board',
      priority: 'urgent',
      labels: ['web', 'ui'],
      dependsOn: ['ARC-0001'],
      acceptance: 'It shows up',
      needsPlanning: false,
    });
  });

  it('offers the labels of the board and the dispatcher keywords for a new ticket', async () => {
    const { api } = boardServer();
    for (const [route, handler] of Object.entries(knownValueRoutes())) api.set(route, handler);
    renderApp('/board');
    await screen.findByText('Show the board');
    await userEvent.click(screen.getByRole('button', { name: 'New ticket' }));

    const form = dialog();
    await userEvent.type(form.getByRole('textbox', { name: 'Title' }), 'Add tickets');
    const labels = form.getByRole('combobox', { name: 'Labels' });
    await userEvent.type(labels, 'web, a');
    const list = form.getByRole('listbox', { name: 'Labels' });
    await waitFor(() => {
      expect(optionNames(list)).toEqual(['api', 'auto', 'account:max', 'profile:large']);
    });
    await userEvent.keyboard('{ArrowDown}{ArrowDown}{Enter}');
    expect(labels).toHaveValue('web, auto, ');
    await userEvent.click(form.getByRole('button', { name: 'Create' }));

    expect(await screen.findByText('ARC-0002 created.')).toBeInTheDocument();
    const [request] = api.requests(
      `POST /api/v1/projects/${board().projectId}/boards/${BOARD_ID}/tickets`,
    );
    expect(await request?.clone().json()).toMatchObject({ labels: ['web', 'auto'] });
  });

  it('names the existing ticket of a duplicate and creates it anyway on request', async () => {
    const { api } = boardServer();
    renderApp('/board');
    await screen.findByText('Show the board');
    await userEvent.click(screen.getByRole('button', { name: 'New ticket' }));
    const form = dialog();
    await userEvent.type(form.getByRole('textbox', { name: 'Title' }), 'Show the board');
    await userEvent.click(form.getByRole('button', { name: 'Create' }));

    expect(await form.findByRole('alert')).toHaveTextContent(
      'An open ticket with this title already exists: ARC-0001.',
    );
    await userEvent.click(form.getByRole('button', { name: 'Create anyway' }));
    expect(await screen.findByText('ARC-0002 created.')).toHaveAttribute('role', 'status');
    const requests = api.requests(
      `POST /api/v1/projects/${board().projectId}/boards/${BOARD_ID}/tickets`,
    );
    expect(await requests.at(-1)?.clone().json()).toMatchObject({ allowDuplicate: true });
  });

  it('shows a field problem under its field and keeps the form message for the rest', async () => {
    const { api } = boardServer();
    api.set(`POST /api/v1/projects/${board().projectId}/boards/${BOARD_ID}/tickets`, () =>
      problem(422, 'validation', 'The ticket is invalid.', [
        { field: 'title', message: 'The title is too long.' },
      ]),
    );
    renderApp('/board');
    await screen.findByText('Show the board');
    await userEvent.click(screen.getByRole('button', { name: 'New ticket' }));
    const form = dialog();
    await userEvent.type(form.getByRole('textbox', { name: 'Title' }), 'Long');
    await userEvent.click(form.getByRole('button', { name: 'Create' }));

    const title = form.getByRole('textbox', { name: 'Title' });
    expect(await form.findByText('The title is too long.')).toBeInTheDocument();
    expect(title).toHaveAttribute('aria-invalid', 'true');
    expect(title).toHaveAccessibleDescription('The title is too long.');
    expect(form.queryByRole('alert')).not.toBeInTheDocument();
  });

  it('asks before it discards the input of a new ticket', async () => {
    const { api } = boardServer();
    renderApp('/board');
    await screen.findByText('Show the board');
    await userEvent.click(screen.getByRole('button', { name: 'New ticket' }));
    await userEvent.type(dialog().getByRole('textbox', { name: 'Title' }), 'Half done');
    const form = screen.getByRole('dialog', { name: /New ticket/ });
    const backdrop = form.parentElement;
    if (!backdrop) throw new Error('The ticket dialog has no backdrop.');
    await userEvent.click(backdrop);

    const confirm = within(screen.getByRole('alertdialog', { name: 'Discard input' }));
    await userEvent.click(backdrop);
    await userEvent.click(confirm.getByRole('button', { name: 'Keep editing' }));
    expect(dialog().getByRole('textbox', { name: 'Title' })).toHaveValue('Half done');
    await userEvent.click(dialog().getByRole('button', { name: 'Cancel' }));
    await userEvent.click(screen.getByRole('button', { name: 'Discard' }));
    expect(screen.queryByRole('dialog', { name: /New ticket/ })).not.toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'New ticket' })).toHaveFocus();
    expect(
      api.requests(`POST /api/v1/projects/${board().projectId}/boards/${BOARD_ID}/tickets`),
    ).toHaveLength(0);
  });

  it('refetches the board when the change stream reports a ticket change', async () => {
    const server = boardServer();
    renderApp('/board');
    await screen.findByText('Show the board');
    await waitFor(() => {
      expect(FakeEventSource.instances).not.toHaveLength(0);
    });
    server.bumpElsewhere('ARC-0001', { title: 'Show the board live' });
    act(() => {
      FakeEventSource.latest().emit(
        'change',
        { seq: 4, entity: 'ticket', entityId: 'x', op: 'update', at: 2 },
        '4',
      );
    });
    expect(await screen.findByText('Show the board live')).toBeInTheDocument();
    expect(ticketKeys.list(BOARD_ID)).toEqual(['tickets', 'list', BOARD_ID]);
    expect(boardKeys.list()).toEqual(['boards', 'list']);
  });
});
