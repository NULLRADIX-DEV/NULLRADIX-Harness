import { fireEvent, screen, waitFor, within } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { describe, expect, it, vi } from 'vitest';
import { boardServer, entry, ticket } from '../../test/boardServer';
import { json, problem } from '../../test/fakeApi';
import { renderApp } from '../../test/renderApp';
import { dispatchRun } from '../../test/runFixtures';
import type { Ticket } from '../tickets/queries';

function key(number: number): string {
  return `ARC-${String(number).padStart(4, '0')}`;
}

async function setup(
  overrides: Record<number, Partial<Ticket>> = {},
  count = 3,
  prepare: (server: ReturnType<typeof boardServer>) => void = () => undefined,
) {
  const entries = Array.from({ length: count }, (_, at) =>
    entry(ticket({ number: at + 1, title: `Card ${String(at + 1)}`, ...overrides[at + 1] })),
  );
  const server = boardServer({ entries });
  prepare(server);
  renderApp('/board');
  await screen.findByText('Card 1');
  return server;
}

function card(title: string) {
  const found = screen.getByText(title).closest<HTMLElement>('article');
  if (found === null) throw new Error('no card');
  return found;
}

function region(name: string) {
  return screen.getByRole('region', { name });
}

function select(...titles: string[]) {
  for (const title of titles) {
    fireEvent.click(within(card(title)).getByRole('button', { name: new RegExp(title) }), {
      ctrlKey: true,
    });
  }
}

async function chooseMove(target: string) {
  await userEvent.click(screen.getByRole('button', { name: 'Move to' }));
  await userEvent.click(screen.getByRole('menuitem', { name: target }));
}

describe('bulk actions', () => {
  it('selects with Ctrl+click and a range with Shift+click, and opens with a plain click', async () => {
    await setup({}, 4);
    select('Card 1');
    expect(card('Card 1')).toHaveAttribute('data-selected', 'true');
    expect(card('Card 2')).not.toHaveAttribute('data-selected');
    fireEvent.click(within(card('Card 3')).getByRole('button', { name: /Card 3/ }), {
      shiftKey: true,
    });
    expect(screen.getByRole('toolbar')).toHaveTextContent('3 selected');
    expect(card('Card 4')).not.toHaveAttribute('data-selected');
    await userEvent.click(within(card('Card 4')).getByRole('button', { name: /Card 4/ }));
    expect(card('Card 1')).not.toHaveAttribute('data-selected');
    expect(screen.queryByRole('toolbar')).toBeNull();
    expect(await screen.findByRole('dialog')).toBeInTheDocument();
  });

  it('toggles the focused card with X and clears with Escape', async () => {
    await setup();
    within(card('Card 2'))
      .getByRole('button', { name: /Card 2/ })
      .focus();
    await userEvent.keyboard('x');
    expect(card('Card 2')).toHaveAttribute('data-selected', 'true');
    expect(screen.getByRole('toolbar', { name: 'Bulk actions' })).toHaveTextContent('1 selected');
    await userEvent.keyboard('{Escape}');
    expect(screen.queryByRole('toolbar')).toBeNull();
    expect(card('Card 2')).not.toHaveAttribute('data-selected');
  });

  it('clears the selection from the bar', async () => {
    await setup();
    select('Card 1');
    await userEvent.click(screen.getByRole('button', { name: 'Clear' }));
    expect(screen.queryByRole('toolbar')).toBeNull();
  });

  it('disables the statuses no selected card can take', async () => {
    await setup({ 1: { dependsOpen: ['ARC-0009'], waiting: true, column: 'waiting' } });
    select('Card 1');
    await userEvent.click(screen.getByRole('button', { name: 'Move to' }));
    expect(screen.getByRole('menuitem', { name: 'In progress' })).toBeDisabled();
    expect(screen.getByRole('menuitem', { name: 'Planned' })).toBeEnabled();
  });

  it('moves the selection with one summary toast and Undo restores each ticket', async () => {
    const server = await setup();
    select('Card 1', 'Card 2');
    await chooseMove('Planned');
    expect((await screen.findAllByText('Moved 2 tickets to Planned')).length).toBeGreaterThan(0);
    await waitFor(() => {
      expect(within(region('Planned')).getByText('Card 1')).toBeVisible();
      expect(within(region('Planned')).getByText('Card 2')).toBeVisible();
    });
    expect(server.entries.get(key(1))?.ticket.status).toBe('planned');
    expect(screen.queryByRole('toolbar')).toBeNull();
    await userEvent.click(screen.getByRole('button', { name: 'Undo' }));
    await waitFor(() => {
      expect(within(region('Backlog')).getByText('Card 1')).toBeVisible();
      expect(within(region('Backlog')).getByText('Card 2')).toBeVisible();
    });
    expect(server.entries.get(key(2))?.ticket.status).toBe('backlog');
  });

  it('reports a partial failure in one danger toast and keeps the failed one selected', async () => {
    const server = await setup();
    server.api.set(`POST /api/v1/tickets/${key(2)}/move`, () =>
      problem(409, 'version-conflict', 'the ticket changed'),
    );
    select('Card 1', 'Card 2', 'Card 3');
    await chooseMove('Planned');
    expect(await screen.findByRole('alert')).toHaveTextContent('Moved 2 of 3 - 1 failed: ARC-0002');
    await waitFor(() => {
      expect(within(region('Backlog')).getByText('Card 2')).toBeVisible();
    });
    expect(card('Card 2')).toHaveAttribute('data-selected', 'true');
    expect(card('Card 1')).not.toHaveAttribute('data-selected');
  });

  it('skips a ticket Done would refuse and says so', async () => {
    const server = await setup({ 2: { acceptance: 'It shows' } });
    select('Card 1', 'Card 2');
    await chooseMove('Done');
    expect(await screen.findByText('Moved 1 of 2 - 1 skipped: ARC-0001')).toBeInTheDocument();
    expect(server.api.requests(`POST /api/v1/tickets/${key(1)}/move`)).toHaveLength(0);
  });

  it('runs at most four changes at a time', async () => {
    const server = await setup({}, 6);
    let running = 0;
    let peak = 0;
    for (let number = 1; number <= 6; number += 1) {
      const route = `POST /api/v1/tickets/${key(number)}/move`;
      const real = server.api.get(route);
      server.api.set(route, async (request) => {
        running += 1;
        peak = Math.max(peak, running);
        await new Promise((resolve) => setTimeout(resolve, 5));
        running -= 1;
        return real?.(request) ?? problem(500, 'unreachable', 'no route');
      });
    }
    select(...Array.from({ length: 6 }, (_, at) => `Card ${String(at + 1)}`));
    await chooseMove('Planned');
    await screen.findAllByText('Moved 6 tickets to Planned');
    expect(peak).toBeLessThanOrEqual(4);
    expect(peak).toBeGreaterThan(1);
  });

  it('sets a priority and adds a label to every selected ticket', async () => {
    const server = await setup({ 2: { labels: ['bug'] } });
    select('Card 1', 'Card 2');
    await userEvent.click(
      within(screen.getByRole('toolbar')).getByRole('button', { name: 'Priority' }),
    );
    await userEvent.click(screen.getByRole('menuitem', { name: 'High' }));
    expect((await screen.findAllByText('Set 2 tickets to High priority')).length).toBeGreaterThan(
      0,
    );
    expect(server.entries.get(key(1))?.ticket.priority).toBe('high');
    select('Card 1', 'Card 2');
    const add = screen.getByRole('button', { name: 'Add label' });
    await waitFor(() => {
      expect(add).toBeEnabled();
    });
    await userEvent.click(add);
    await userEvent.type(screen.getByRole('combobox', { name: 'Label' }), 'bug{Enter}');
    expect(await screen.findByText('Added bug to 2 tickets')).toBeInTheDocument();
    expect(server.entries.get(key(1))?.ticket.labels).toEqual(['bug']);
    expect(server.entries.get(key(2))?.ticket.labels).toEqual(['bug']);
  });

  it('asks once before deleting, lists the keys and deletes them', async () => {
    const server = await setup({}, 12);
    select(...Array.from({ length: 12 }, (_, at) => `Card ${String(at + 1)}`));
    await userEvent.click(screen.getByRole('button', { name: 'Delete' }));
    const dialog = screen.getByRole('alertdialog');
    expect(dialog).toHaveTextContent('Delete 12 tickets for good? This cannot be undone.');
    expect(dialog).toHaveTextContent('ARC-0010');
    expect(dialog).not.toHaveTextContent('ARC-0011');
    expect(dialog).toHaveTextContent('+2 more');
    expect(server.entries.size).toBe(12);
    await userEvent.click(within(dialog).getByRole('button', { name: 'Delete tickets' }));
    expect(await screen.findByText('Deleted 12 tickets')).toBeInTheDocument();
    expect(server.entries.size).toBe(0);
  });

  it('does not delete when the dialog is cancelled', async () => {
    const server = await setup();
    select('Card 1');
    await userEvent.click(screen.getByRole('button', { name: 'Delete' }));
    await userEvent.click(screen.getByRole('button', { name: 'Cancel' }));
    expect(server.entries.size).toBe(3);
    expect(screen.getByRole('toolbar')).toBeInTheDocument();
  });

  it('drags the whole selection when it sits in one column', async () => {
    await setup();
    select('Card 1', 'Card 2');
    const data = { dataTransfer: { setData: vi.fn(), effectAllowed: '', dropEffect: '' } };
    fireEvent.dragStart(card('Card 1'), data);
    fireEvent.dragOver(region('Planned'), data);
    fireEvent.drop(region('Planned'), data);
    expect((await screen.findAllByText('Moved 2 tickets to Planned')).length).toBeGreaterThan(0);
    await waitFor(() => {
      expect(within(region('Planned')).getByText('Card 2')).toBeVisible();
    });
    expect(within(region('Backlog')).getByText('Card 3')).toBeVisible();
  });
});

function runOn(number: number) {
  const base = dispatchRun();
  return dispatchRun({
    status: 'running',
    finishedAt: null,
    label: `${key(number)} work`,
    ...(base.dispatch ? { dispatch: { ...base.dispatch, subjectKey: key(number) } } : {}),
  });
}

function transfer() {
  return { dataTransfer: { setData: vi.fn(), effectAllowed: '', dropEffect: '' } };
}

describe('bulk moves and cards held by a run', () => {
  async function held() {
    const server = await setup({}, 3, ({ api }) => {
      api.set('GET /api/v1/runs', () => json(200, { items: [runOn(2)] }));
    });
    await waitFor(() => {
      expect(card('Card 2')).toHaveAttribute('draggable', 'false');
    });
    return server;
  }

  it('skips a held card in a bulk move and says which run holds it', async () => {
    const server = await held();
    select('Card 1', 'Card 2', 'Card 3');
    await chooseMove('Planned');
    expect(
      await screen.findByText(
        /Moved 2 of 3 - 1 skipped: ARC-0002\. ARC-0002: held by run "ARC-0002 work"/,
      ),
    ).toBeInTheDocument();
    expect(server.api.requests(`POST /api/v1/tickets/${key(2)}/move`)).toHaveLength(0);
    expect(server.entries.get(key(1))?.ticket.status).toBe('planned');
    expect(server.entries.get(key(2))?.ticket.status).toBe('backlog');
  });

  it('skips a held card in a group drag the same way', async () => {
    const server = await held();
    select('Card 1', 'Card 2', 'Card 3');
    const data = transfer();
    fireEvent.dragStart(card('Card 1'), data);
    fireEvent.dragOver(region('Planned'), data);
    fireEvent.drop(region('Planned'), data);
    expect(
      await screen.findByText(
        /Moved 2 of 3 - 1 skipped: ARC-0002\. ARC-0002: held by run "ARC-0002 work"/,
      ),
    ).toBeInTheDocument();
    expect(server.api.requests(`POST /api/v1/tickets/${key(2)}/move`)).toHaveLength(0);
  });
});

describe('bulk moves into a run column', () => {
  const planned = { status: 'planned', column: 'planned' } as const;

  it('says the runs started and offers no Undo', async () => {
    await setup({ 1: planned, 2: planned });
    select('Card 1', 'Card 2');
    await chooseMove('In progress');
    expect(
      (await screen.findAllByText('Moved 2 tickets to In progress; the work runs started')).length,
    ).toBeGreaterThan(0);
    expect(screen.queryByRole('button', { name: 'Undo' })).toBeNull();
  });

  it('keeps the reason of the daemon for each ticket that failed', async () => {
    const server = await setup({ 1: planned, 2: planned, 3: planned });
    server.api.set(`POST /api/v1/tickets/${key(2)}/move`, () =>
      problem(422, 'work-not-ready', 'no plan'),
    );
    server.api.set(`POST /api/v1/tickets/${key(3)}/move`, () =>
      problem(503, 'work-start-failed', 'git could not add the folder'),
    );
    select('Card 1', 'Card 2', 'Card 3');
    await chooseMove('In progress');
    const alert = await screen.findByRole('alert');
    expect(alert).toHaveTextContent(
      'Moved 1 of 3; the work run started - 2 failed: ARC-0002, ARC-0003',
    );
    expect(alert).toHaveTextContent('ARC-0002: The work cannot start: no plan');
    expect(alert).toHaveTextContent(
      'ARC-0003: The run could not start: git could not add the folder',
    );
  });
  it('caps the reasons of a long failure like the keys', async () => {
    const server = await setup({ 1: planned, 2: planned, 3: planned, 4: planned, 5: planned }, 5);
    for (const number of [2, 3, 4, 5]) {
      server.api.set(`POST /api/v1/tickets/${key(number)}/move`, () =>
        problem(422, 'work-not-ready', `no plan ${String(number)}`),
      );
    }
    select('Card 1', 'Card 2', 'Card 3', 'Card 4', 'Card 5');
    await chooseMove('In progress');
    const alert = await screen.findByRole('alert');
    expect(alert).toHaveTextContent(
      'Moved 1 of 5; the work run started - 4 failed: ARC-0002, ARC-0003, ARC-0004 +1 more.',
    );
    expect(alert).toHaveTextContent(
      'ARC-0002: The work cannot start: no plan 2; ARC-0003: The work cannot start: no plan 3; ' +
        'ARC-0004: The work cannot start: no plan 4 +1 more',
    );
    expect(alert).not.toHaveTextContent('ARC-0005: ');
  });

  it('says nothing of runs when none of the moves went through', async () => {
    const server = await setup({ 1: planned });
    server.api.set(`POST /api/v1/tickets/${key(1)}/move`, () =>
      problem(422, 'work-not-ready', 'no plan'),
    );
    select('Card 1');
    await chooseMove('In progress');
    expect(await screen.findByRole('alert')).not.toHaveTextContent('started');
  });
});

describe('bulk Undo and run columns', () => {
  it('offers no Undo when the tickets leave a run column', async () => {
    await setup({
      1: { status: 'in-progress', column: 'in-progress' },
      2: { status: 'in-progress', column: 'in-progress' },
    });
    select('Card 1', 'Card 2');
    await chooseMove('Planned');
    expect((await screen.findAllByText('Moved 2 tickets to Planned')).length).toBeGreaterThan(0);
    expect(screen.queryByRole('button', { name: 'Undo' })).toBeNull();
  });

  it('does not undo a ticket a run has taken since, and restores the others', async () => {
    const server = await setup();
    select('Card 1', 'Card 2');
    await chooseMove('Planned');
    expect((await screen.findAllByText('Moved 2 tickets to Planned')).length).toBeGreaterThan(0);

    server.bumpElsewhere(key(2), { status: 'in-progress', column: 'in-progress' });
    await userEvent.click(screen.getByRole('button', { name: 'Undo' }));
    expect(
      await screen.findByText(
        'Restored 1 of 2 - 1 skipped: ARC-0002. ARC-0002: in In progress now, a run has started',
      ),
    ).toBeInTheDocument();
    expect(server.entries.get(key(1))?.ticket.status).toBe('backlog');
    expect(server.entries.get(key(2))?.ticket.status).toBe('in-progress');
    expect(server.api.requests(`POST /api/v1/tickets/${key(2)}/move`)).toHaveLength(1);
  });

  it('does not undo a ticket a run holds', async () => {
    const server = await setup();
    select('Card 1', 'Card 2');
    await chooseMove('Planned');
    expect((await screen.findAllByText('Moved 2 tickets to Planned')).length).toBeGreaterThan(0);

    server.api.set('GET /api/v1/runs', () => json(200, { items: [runOn(1)] }));
    await userEvent.click(screen.getByRole('button', { name: 'Undo' }));
    expect(
      await screen.findByText(
        'Restored 1 of 2 - 1 skipped: ARC-0001. ARC-0001: held by run "ARC-0001 work"',
      ),
    ).toBeInTheDocument();
    expect(server.entries.get(key(1))?.ticket.status).toBe('planned');
    expect(server.entries.get(key(2))?.ticket.status).toBe('backlog');
  });
});
