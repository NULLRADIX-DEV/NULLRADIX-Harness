import { fireEvent, screen, waitFor, within } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { describe, expect, it, vi } from 'vitest';
import { boardServer, entry, ticket } from '../../test/boardServer';
import { json, problem } from '../../test/fakeApi';
import { gate } from '../../test/gate';
import { renderApp } from '../../test/renderApp';
import { activeSession, dispatchRun } from '../../test/runFixtures';
import type { Ticket } from '../tickets/queries';

const MOVE = 'POST /api/v1/tickets/ARC-0001/move';
const RUNS = 'GET /api/v1/runs';

function transfer() {
  return { dataTransfer: { setData: vi.fn(), effectAllowed: '', dropEffect: '' } };
}

function region(name: string) {
  return screen.getByRole('region', { name });
}

function drag(card: HTMLElement, target: HTMLElement) {
  const data = transfer();
  fireEvent.dragStart(card, data);
  fireEvent.dragOver(target, data);
  fireEvent.drop(target, data);
}

async function setup(overrides: Partial<Ticket> = {}) {
  const server = boardServer({
    entries: [entry(ticket({ number: 1, title: 'Drag me', ...overrides }))],
  });
  const { router } = renderApp('/board');
  const card = (await screen.findByText('Drag me')).closest<HTMLElement>('article');
  if (card === null) throw new Error('no card');
  return { server, card, router };
}

async function toasted(text: string) {
  const found = await screen.findAllByText(text);
  expect(found.length).toBeGreaterThan(0);
}

async function inColumn(name: string) {
  await waitFor(() => {
    expect(within(region(name)).getByText('Drag me')).toBeVisible();
  });
}

describe('dragging cards', () => {
  it('moves the card at once, with the usual toast and Undo', async () => {
    const answer = gate();
    const { server, card } = await setup();
    const real = server.api.get(MOVE);
    server.api.set(MOVE, async (request) => {
      await answer.opened;
      return real?.(request) ?? json(500, {});
    });
    drag(card, region('Planned'));
    await inColumn('Planned');
    expect(within(region('Backlog')).queryByText('Drag me')).toBeNull();
    answer.open();
    await toasted('ARC-0001 moved to Planned');
    await userEvent.click(screen.getByRole('button', { name: 'Undo' }));
    await inColumn('Backlog');
  });

  it('puts the card back with a danger toast when the daemon refuses', async () => {
    const { server, card } = await setup();
    server.api.set(MOVE, () => problem(409, 'version-conflict', 'the ticket changed'));
    drag(card, region('Planned'));
    expect(await screen.findByRole('alert')).toHaveTextContent('changed in the meantime');
    await inColumn('Backlog');
    expect(within(region('Planned')).queryByText('Drag me')).toBeNull();
  });

  it('marks the columns that take the card and the ones that do not', async () => {
    const { card } = await setup({
      column: 'waiting',
      dependsOpen: ['ARC-0002'],
      waiting: true,
    });
    fireEvent.dragStart(card, transfer());
    expect(region('In progress')).toHaveAttribute('data-drop', 'no');
    expect(region('Planned')).toHaveAttribute('data-drop', 'ok');
    expect(region('Waiting')).toHaveAttribute('data-drop', 'source');
    fireEvent.dragOver(region('Planned'), transfer());
    expect(region('Planned')).toHaveAttribute('data-drop', 'over');
    fireEvent.dragEnd(card);
    expect(region('Planned')).not.toHaveAttribute('data-drop');
  });

  it('ignores a drop on a column that does not take the card', async () => {
    const { server, card } = await setup({ dependsOpen: ['ARC-0002'], waiting: true });
    drag(card, region('In progress'));
    drag(card, region('Waiting'));
    expect(server.api.requests(MOVE)).toHaveLength(0);
  });

  it('opens the panel instead of guessing when Done needs acceptance', async () => {
    const { server, card } = await setup();
    drag(card, region('Done'));
    expect(
      await screen.findByText('Add an acceptance to move ARC-0001 to Done'),
    ).toBeInTheDocument();
    expect(server.api.requests(MOVE)).toHaveLength(0);
    expect(await screen.findByRole('dialog')).toBeInTheDocument();
  });

  it('moves to Done when the ticket has acceptance', async () => {
    const { card } = await setup({ acceptance: 'It shows' });
    drag(card, region('Done'));
    await toasted('ARC-0001 moved to Done');
  });

  it('moves the focused card with Shift+Arrow and keeps focus on it', async () => {
    const { server, card } = await setup();
    within(card)
      .getByRole('button', { name: /Drag me/ })
      .focus();
    await userEvent.keyboard('{Shift>}{ArrowRight}{/Shift}');
    await toasted('ARC-0001 moved to Planned');
    await inColumn('Planned');
    await waitFor(() => {
      expect(document.activeElement).toBe(
        within(region('Planned')).getByText('Drag me').closest('.db-card-open'),
      );
    });
    await userEvent.keyboard('{Shift>}{ArrowLeft}{/Shift}');
    await inColumn('Backlog');
    const sent = await Promise.all(server.api.requests(MOVE).map((request) => request.json()));
    expect(sent).toMatchObject([{ status: 'planned' }, { status: 'backlog' }]);
  });

  it('steps from Planned to Blocked without starting the work', async () => {
    const { server, card } = await setup({ status: 'planned', column: 'planned' });
    within(card)
      .getByRole('button', { name: /Drag me/ })
      .focus();
    await userEvent.keyboard('{Shift>}{ArrowRight}{/Shift}');
    await inColumn('Blocked');
    const sent = await Promise.all(server.api.requests(MOVE).map((request) => request.json()));
    expect(sent).toHaveLength(1);
    expect(sent[0]).toMatchObject({ status: 'blocked' });
  });
});

describe('moves that start a run', () => {
  const planned = { status: 'planned', column: 'planned' } as const;

  it('shows why a move could not start the work', async () => {
    const { server, card } = await setup(planned);
    server.api.set(MOVE, () => problem(422, 'work-not-ready', 'no plan'));
    drag(card, region('In progress'));
    expect(await screen.findByRole('alert')).toHaveTextContent('The work cannot start: no plan');
    await inColumn('Planned');
    expect(within(region('In progress')).queryByText('Drag me')).toBeNull();
  });

  it('shows the reason of a start that failed', async () => {
    const { server, card } = await setup(planned);
    server.api.set(MOVE, () => problem(503, 'work-start-failed', 'git could not add the folder'));
    drag(card, region('In progress'));
    expect(await screen.findByRole('alert')).toHaveTextContent('git could not add the folder');
    await inColumn('Planned');
  });

  it.each([
    ['dispatch-paused', 'The dispatcher is paused. Resume it or wait for the pause to end.'],
    ['dispatch-no-account', 'No Claude account is free right now. Try again when a limit resets.'],
  ])('words %s the way the planning does', async (code, text) => {
    const { server, card } = await setup();
    server.api.set(MOVE, () => problem(409, code, 'the start was refused'));
    drag(card, region('In planning'));
    expect(await screen.findByRole('alert')).toHaveTextContent(text);
    await inColumn('Backlog');
  });

  it('words a missing account for a work start too', async () => {
    const { server, card } = await setup(planned);
    server.api.set(MOVE, () => problem(409, 'dispatch-no-account', 'the start was refused'));
    drag(card, region('In progress'));
    expect(await screen.findByRole('alert')).toHaveTextContent(
      'No Claude account is free right now. Try again when a limit resets.',
    );
    await inColumn('Planned');
  });

  it('words a refused planning like the Plan button does', async () => {
    const { server, card } = await setup();
    server.api.set(MOVE, () => problem(422, 'plan-no-repo', 'ARC-0001 is not on a board'));
    drag(card, region('In planning'));
    expect(await screen.findByRole('alert')).toHaveTextContent('Set the repository of the board');
    await inColumn('Backlog');
  });

  it('leads a start without a free account to the accounts', async () => {
    const { server, card, router } = await setup();
    server.api.set(MOVE, () => problem(409, 'dispatch-no-account', 'the start was refused'));
    drag(card, region('In planning'));
    await userEvent.click(await screen.findByRole('button', { name: 'Open accounts' }));
    expect(router.state.location).toMatchObject({ pathname: '/settings', hash: '#accounts' });
  });

  it('leads a planning without a repository to the repository of its board', async () => {
    const { server, card } = await setup();
    server.api.set(MOVE, () => problem(422, 'plan-no-repo', 'ARC-0001 is not on a board'));
    drag(card, region('In planning'));
    await userEvent.click(await screen.findByRole('button', { name: 'Link a repository' }));
    expect(await screen.findByRole('dialog', { name: 'Repository of Main' })).toBeInTheDocument();
  });

  it('offers no fix for a refusal that has none', async () => {
    const { server, card } = await setup();
    server.api.set(MOVE, () => problem(409, 'dispatch-paused', 'the start was refused'));
    drag(card, region('In planning'));
    await screen.findByRole('alert');
    expect(screen.queryByRole('button', { name: 'Open accounts' })).toBeNull();
  });

  it('prefixes the other refusals of a planning start with their detail', async () => {
    const { server, card } = await setup();
    server.api.set(MOVE, () => problem(422, 'plan-waiting-person', 'a person must decide first'));
    drag(card, region('In planning'));
    expect(await screen.findByRole('alert')).toHaveTextContent(
      'The plan cannot start: a person must decide first',
    );
    await inColumn('Backlog');
  });

  it('says the work run started and offers no Undo, which would leave the run going', async () => {
    const { card } = await setup(planned);
    drag(card, region('In progress'));
    await toasted('ARC-0001 moved to In progress; the work run started');
    expect(screen.queryByRole('button', { name: 'Undo' })).toBeNull();
  });

  it('says the plan run started and offers no Undo', async () => {
    const { card } = await setup();
    drag(card, region('In planning'));
    await toasted('ARC-0001 moved to In planning; the plan run started');
    expect(screen.queryByRole('button', { name: 'Undo' })).toBeNull();
  });

  it('offers no Undo for a move out of a run column that would start the run again', async () => {
    const { card } = await setup({ status: 'in-progress', column: 'in-progress' });
    drag(card, region('Blocked'));
    await toasted('ARC-0001 moved to Blocked');
    expect(screen.queryByRole('button', { name: 'Undo' })).toBeNull();
  });

  it('does not undo a move once the ticket sits in a run column', async () => {
    const { server, card } = await setup();
    drag(card, region('Planned'));
    await toasted('ARC-0001 moved to Planned');
    // the dispatcher took it on while the toast was up
    server.bumpElsewhere('ARC-0001', { status: 'in-progress', column: 'in-progress' });
    await userEvent.click(screen.getByRole('button', { name: 'Undo' }));
    await toasted('ARC-0001 is in In progress now, a run has started; the move was not undone.');
    expect(server.api.requests(MOVE)).toHaveLength(1);
  });

  it('does not undo a move while a run holds the ticket', async () => {
    const { server, card } = await setup();
    drag(card, region('Planned'));
    await toasted('ARC-0001 moved to Planned');
    server.api.set(RUNS, () =>
      json(200, { items: [dispatchRun({ status: 'running', finishedAt: null })] }),
    );
    await userEvent.click(screen.getByRole('button', { name: 'Undo' }));
    await toasted('ARC-0001 is held by run "ARC-0001 work"; the move was not undone.');
    expect(server.api.requests(MOVE)).toHaveLength(1);
  });

  it('names the run that holds the ticket when the daemon refuses', async () => {
    const { server, card } = await setup(planned);
    server.api.set(MOVE, () => problem(409, 'ticket-run-under-way', 'ARC-0001 has a run'));
    drag(card, region('In progress'));
    expect(await screen.findByRole('alert')).toHaveTextContent('ARC-0001 has a run');
    await inColumn('Planned');
  });

  it('reads the runs again after a move into a run column', async () => {
    const { server, card } = await setup(planned);
    server.api.set(RUNS, () => json(200, { items: [] }));
    const before = server.api.requests(RUNS).length;
    drag(card, region('In progress'));
    await toasted('ARC-0001 moved to In progress; the work run started');
    await waitFor(() => {
      expect(server.api.requests(RUNS).length).toBeGreaterThan(before);
    });
  });

  it('does not read the runs again after a move that starts none', async () => {
    const { server, card } = await setup();
    server.api.set(RUNS, () => json(200, { items: [] }));
    const before = server.api.requests(RUNS).length;
    drag(card, region('Planned'));
    await toasted('ARC-0001 moved to Planned');
    expect(server.api.requests(RUNS)).toHaveLength(before);
  });

  it('does not drag a card with a run under way and says which run holds it', async () => {
    const { api } = boardServer({
      entries: [
        entry(
          ticket({ number: 1, title: 'Drag me', status: 'in-progress', column: 'in-progress' }),
        ),
      ],
    });
    api.set(RUNS, () =>
      json(200, { items: [dispatchRun({ status: 'running', finishedAt: null })] }),
    );
    renderApp('/board');
    const card = (await screen.findByText('Drag me')).closest<HTMLElement>('article');
    if (card === null) throw new Error('no card');
    await waitFor(() => {
      expect(card).toHaveAttribute('draggable', 'false');
    });
    expect(card).toHaveAttribute('aria-roledescription', 'card');
    expect(card.querySelector('.running-row')).toHaveAttribute(
      'title',
      expect.stringContaining('ARC-0001 work'),
    );
  });
});

describe('cards with an interactive session', () => {
  async function withWork(runs: unknown[], sessions: unknown[]) {
    const { api } = boardServer({
      entries: [
        entry(
          ticket({ number: 1, title: 'Drag me', status: 'in-progress', column: 'in-progress' }),
        ),
      ],
    });
    api.set(RUNS, () => json(200, { items: runs }));
    api.set('GET /api/v1/sessions', () => json(200, { items: sessions }));
    renderApp('/board');
    const card = (await screen.findByText('Drag me')).closest<HTMLElement>('article');
    if (card === null) throw new Error('no card');
    return { api, card };
  }

  it('does not freeze a card: only a run holds it', async () => {
    const { api, card } = await withWork([], [activeSession()]);
    expect(await within(card).findByText('Working')).toBeInTheDocument();
    expect(card).toHaveAttribute('draggable', 'true');
    expect(card).toHaveAttribute('aria-roledescription', 'draggable card');
    drag(card, region('Blocked'));
    await vi.waitFor(() => {
      expect(api.requests(MOVE)).toHaveLength(1);
    });
  });

  it('is held all the same while a run is under way, even next to a newer session', async () => {
    const { card } = await withWork(
      [dispatchRun({ status: 'running', finishedAt: null, startedAt: 1_000 })],
      [activeSession({ startedAt: 9_000 })],
    );
    await waitFor(() => {
      expect(card).toHaveAttribute('draggable', 'false');
    });
    expect(card).toHaveAttribute('aria-roledescription', 'card');
  });
});
