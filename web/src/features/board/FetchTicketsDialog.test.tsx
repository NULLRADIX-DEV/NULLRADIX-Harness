import { act, screen, waitFor, within } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { describe, expect, it } from 'vitest';
import { board, BOARD_ID, ticket } from '../../test/boardServer';
import { boardAdminServer, boardNumber } from '../../test/boardAdminServer';
import { FakeEventSource } from '../../test/eventSource';
import { json, problem } from '../../test/fakeApi';
import { gate } from '../../test/gate';
import { renderApp } from '../../test/renderApp';
import { choose } from '../../test/select';
import type { Ticket } from '../tickets/queries';
import { TOO_MANY_MESSAGE } from './FetchTicketsDialog';

const MAIN = boardNumber(1, { id: BOARD_ID, name: 'Main' });
const ROADMAP = boardNumber(2, { name: 'Roadmap' });
const PLANS = boardNumber(3, { name: 'Plans' });
const ELSEWHERE = board({
  id: '0190a0b0-0000-7000-8000-0000000000b9',
  projectId: '0190a0b0-0000-7000-8000-000000000002',
  projectKey: 'OPS',
  name: 'Ops',
});

const IMPORT = `POST /api/v1/projects/${MAIN.projectId}/boards/${MAIN.id}/ticket-imports`;
const TITLE = 'Fetch tickets from another board';

function on(board: { id: string }, number: number, overrides: Partial<Ticket> = {}): Ticket {
  return ticket({ number, title: `Ticket ${String(number)}`, boardId: board.id, ...overrides });
}

async function openDialog() {
  await userEvent.click(await screen.findByRole('button', { name: 'Boards' }));
  await userEvent.click(screen.getByRole('menuitem', { name: TITLE }));
  return within(await screen.findByRole('dialog', { name: TITLE }));
}

// The backdrop around the dialog, where a click outside lands.
function backdropOf(): HTMLElement {
  const backdrop = screen.getByRole('dialog', { name: TITLE }).parentElement;
  if (backdrop === null) throw new Error('the dialog has no backdrop');
  return backdrop;
}

function sentKeys(server: ReturnType<typeof boardAdminServer>) {
  return server.api.requests(IMPORT).map(async (request) => {
    const body = (await request.json()) as { ticketKeys: string[] };
    return body.ticketKeys;
  });
}

function changed(entity: string) {
  act(() => {
    FakeEventSource.latest().emit(
      'change',
      { seq: 1, entity, entityId: 'x', op: 'update', at: 1 },
      '1',
    );
  });
}

describe('FetchTicketsDialog', () => {
  it('keeps the menu item off without another board in the project', async () => {
    boardAdminServer({ boards: [MAIN, ELSEWHERE] });
    renderApp('/board');
    await userEvent.click(await screen.findByRole('button', { name: 'Boards' }));
    expect(screen.getByRole('menuitem', { name: TITLE })).toBeDisabled();
  });

  it('opens from the menu once another board of the project exists', async () => {
    boardAdminServer({ boards: [MAIN, ROADMAP] });
    renderApp('/board');
    await userEvent.click(await screen.findByRole('button', { name: 'Boards' }));
    await waitFor(() => {
      expect(screen.getByRole('menuitem', { name: TITLE })).toBeEnabled();
    });
    await userEvent.click(screen.getByRole('menuitem', { name: TITLE }));
    const dialog = within(await screen.findByRole('dialog', { name: TITLE }));
    expect(dialog.getByRole('combobox', { name: 'Source board' })).toHaveTextContent('Roadmap');
  });

  it('offers only the other boards of the same project', async () => {
    boardAdminServer({ boards: [MAIN, ROADMAP, ELSEWHERE, PLANS] });
    renderApp('/board');
    const dialog = await openDialog();
    await userEvent.click(dialog.getByRole('combobox', { name: 'Source board' }));
    const names = (await screen.findAllByRole('option')).map((option) => option.textContent);
    expect(names).toEqual(['Roadmap', 'Plans']);
  });

  it('groups the cards by column, folds done and not needed and ticks per column', async () => {
    boardAdminServer({
      boards: [MAIN, ROADMAP],
      tickets: [
        on(ROADMAP, 1, { assignee: 'ben', priority: 'high' }),
        on(ROADMAP, 2, { priority: 'low' }),
        on(ROADMAP, 3, { status: 'in-progress', column: 'in-progress' }),
        on(ROADMAP, 4, { status: 'done', column: 'done' }),
        on(ROADMAP, 5, { status: 'not-needed', column: 'not-needed' }),
        on(MAIN, 6),
      ],
    });
    renderApp('/board');
    const dialog = await openDialog();
    await dialog.findByRole('button', { name: 'Backlog (2)' });
    const heads = dialog
      .getAllByRole('button', { name: /\(\d+\)$/ })
      .filter((head) => head.hasAttribute('aria-expanded'));
    expect(heads.map((head) => head.textContent)).toEqual([
      'Backlog (2)',
      'In progress (1)',
      'Done (1)',
      'Not needed (1)',
    ]);
    expect(heads.map((head) => head.getAttribute('aria-expanded'))).toEqual([
      'true',
      'true',
      'false',
      'false',
    ]);
    expect(dialog.queryByRole('button', { name: /^Planned/ })).not.toBeInTheDocument();
    expect(dialog.queryByRole('checkbox', { name: /Ticket 4/ })).not.toBeInTheDocument();
    expect(dialog.queryByRole('checkbox', { name: /Ticket 6/ })).not.toBeInTheDocument();

    const first = dialog.getByRole('checkbox', { name: 'ARC-0001 Ticket 1' });
    const row = first.closest('label');
    expect(row).toHaveTextContent('@ben');
    expect(row).toHaveTextContent('High');
    expect(within(row as HTMLElement).getByText('High')).toHaveClass('blocked');
    const backlog = dialog.getByRole('button', { name: 'Backlog (2)' });
    expect(backlog).toHaveAttribute(
      'aria-controls',
      dialog.getByRole('list', { name: 'Backlog' }).id,
    );
    expect(
      dialog.getByRole('checkbox', { name: 'ARC-0003 Ticket 3' }).closest('label'),
    ).not.toHaveTextContent('Normal');

    await userEvent.click(dialog.getByRole('button', { name: 'Select all in Backlog' }));
    expect(dialog.getByRole('button', { name: 'Fetch (2)' })).toBeEnabled();
    expect(first).toBeChecked();
    await userEvent.click(dialog.getByRole('button', { name: 'Select none in Backlog' }));
    expect(dialog.getByRole('button', { name: 'Fetch (0)' })).toBeDisabled();

    await userEvent.click(dialog.getByRole('button', { name: 'Done (1)' }));
    await userEvent.click(dialog.getByRole('checkbox', { name: 'ARC-0004 Ticket 4' }));
    expect(dialog.getByRole('button', { name: 'Fetch (1)' })).toBeEnabled();
  });

  it('sends the keys in display order and reports one ticket', async () => {
    const server = boardAdminServer({
      boards: [MAIN, ROADMAP],
      tickets: [
        on(ROADMAP, 1),
        on(ROADMAP, 2, { status: 'in-progress', column: 'in-progress' }),
        on(ROADMAP, 3),
      ],
    });
    renderApp('/board');
    const dialog = await openDialog();
    await userEvent.click(await dialog.findByRole('checkbox', { name: 'ARC-0002 Ticket 2' }));
    await userEvent.click(dialog.getByRole('checkbox', { name: 'ARC-0003 Ticket 3' }));
    await userEvent.click(dialog.getByRole('checkbox', { name: 'ARC-0001 Ticket 1' }));
    await userEvent.click(dialog.getByRole('button', { name: 'Fetch (3)' }));

    await waitFor(() => {
      expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
    });
    expect(await Promise.all(sentKeys(server))).toEqual([['ARC-0001', 'ARC-0003', 'ARC-0002']]);
    expect(await screen.findByText('3 tickets fetched.')).toBeInTheDocument();
    // the fetched tickets are on this board now
    expect(await screen.findByRole('button', { name: /Ticket 3/ })).toBeInTheDocument();
  });

  it('says one ticket in the singular', async () => {
    boardAdminServer({ boards: [MAIN, ROADMAP], tickets: [on(ROADMAP, 1)] });
    renderApp('/board');
    const dialog = await openDialog();
    await userEvent.click(await dialog.findByRole('checkbox', { name: 'ARC-0001 Ticket 1' }));
    await userEvent.click(dialog.getByRole('button', { name: 'Fetch (1)' }));
    expect(await screen.findByText('1 ticket fetched.')).toBeInTheDocument();
    expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
  });

  it('keeps the dialog and the selection after a refusal and shows the daemon message', async () => {
    const server = boardAdminServer({
      boards: [MAIN, ROADMAP],
      tickets: [on(ROADMAP, 1), on(ROADMAP, 2)],
    });
    server.refuseNext(
      'POST import',
      problem(
        422,
        'ticket-worktree-other-repository',
        'ARC-0001 runs in another repository than this board.',
      ),
    );
    renderApp('/board');
    const dialog = await openDialog();
    await userEvent.click(await dialog.findByRole('checkbox', { name: 'ARC-0001 Ticket 1' }));
    await userEvent.click(dialog.getByRole('checkbox', { name: 'ARC-0002 Ticket 2' }));
    await userEvent.click(dialog.getByRole('button', { name: 'Fetch (2)' }));

    expect(await dialog.findByRole('alert')).toHaveTextContent(
      'ARC-0001 runs in another repository than this board.',
    );
    expect(dialog.getByRole('checkbox', { name: 'ARC-0001 Ticket 1' })).toBeChecked();
    expect(dialog.getByRole('checkbox', { name: 'ARC-0002 Ticket 2' })).toBeChecked();
    expect(dialog.getByRole('button', { name: 'Fetch (2)' })).toBeEnabled();

    await userEvent.click(dialog.getByRole('button', { name: 'Fetch (2)' }));
    expect(await screen.findByText('2 tickets fetched.')).toBeInTheDocument();
  });

  it('clears the refusal when the next try starts', async () => {
    const server = boardAdminServer({ boards: [MAIN, ROADMAP], tickets: [on(ROADMAP, 1)] });
    server.refuseNext('POST import', problem(422, 'input-invalid', 'Not these tickets.'));
    const held = gate();
    const answer = server.api.get(IMPORT);
    renderApp('/board');
    const dialog = await openDialog();
    await userEvent.click(await dialog.findByRole('checkbox', { name: 'ARC-0001 Ticket 1' }));
    await userEvent.click(dialog.getByRole('button', { name: 'Fetch (1)' }));
    expect(await dialog.findByRole('alert')).toHaveTextContent('Not these tickets.');

    server.api.set(IMPORT, async (request) => {
      await held.opened;
      return answer?.(request) ?? problem(404, 'not-found', IMPORT);
    });
    await userEvent.click(dialog.getByRole('button', { name: 'Fetch (1)' }));
    expect(dialog.queryByRole('alert')).not.toBeInTheDocument();
    held.open();
    expect(await screen.findByText('1 ticket fetched.')).toBeInTheDocument();
  });

  it('starts the choice over when the source board changes', async () => {
    const server = boardAdminServer({
      boards: [MAIN, ROADMAP, PLANS],
      tickets: [on(ROADMAP, 1, { status: 'done', column: 'done' }), on(ROADMAP, 2), on(PLANS, 3)],
    });
    server.refuseNext('POST import', problem(409, 'ticket-already-on-board', 'already there'));
    renderApp('/board');
    const dialog = await openDialog();
    await userEvent.click(await dialog.findByRole('checkbox', { name: 'ARC-0002 Ticket 2' }));
    await userEvent.click(dialog.getByRole('button', { name: 'Done (1)' }));
    await userEvent.click(dialog.getByRole('button', { name: 'Fetch (1)' }));
    expect(await dialog.findByRole('alert')).toHaveTextContent('already there');

    await choose(dialog.getByRole('combobox', { name: 'Source board' }), 'Plans');
    expect(await dialog.findByRole('checkbox', { name: 'ARC-0003 Ticket 3' })).not.toBeChecked();
    expect(dialog.queryByRole('alert')).not.toBeInTheDocument();
    expect(dialog.getByRole('button', { name: 'Fetch (0)' })).toBeDisabled();

    await choose(dialog.getByRole('combobox', { name: 'Source board' }), 'Roadmap');
    expect(await dialog.findByRole('checkbox', { name: 'ARC-0002 Ticket 2' })).not.toBeChecked();
    expect(dialog.getByRole('button', { name: 'Done (1)' })).toHaveAttribute(
      'aria-expanded',
      'false',
    );
  });

  it('disables the fetch above 200 tickets and says why', async () => {
    const many = Array.from({ length: 201 }, (_, at) => on(ROADMAP, at + 1));
    boardAdminServer({ boards: [MAIN, ROADMAP], tickets: many });
    renderApp('/board');
    const dialog = await openDialog();
    await userEvent.click(await dialog.findByRole('button', { name: 'Select all in Backlog' }));
    expect(dialog.getByRole('button', { name: 'Fetch (201)' })).toBeDisabled();
    expect(dialog.getByText(TOO_MANY_MESSAGE)).toBeInTheDocument();
    expect(dialog.getByRole('button', { name: 'Fetch (201)' })).toHaveAccessibleDescription(
      TOO_MANY_MESSAGE,
    );
    expect(TOO_MANY_MESSAGE).toBe('At most 200 tickets at once.');

    await userEvent.click(dialog.getByRole('checkbox', { name: 'ARC-0201 Ticket 201' }));
    expect(dialog.getByRole('button', { name: 'Fetch (200)' })).toBeEnabled();
    expect(dialog.queryByText(TOO_MANY_MESSAGE)).not.toBeInTheDocument();
  });

  it('drops a ticked ticket that left the source board', async () => {
    const server = boardAdminServer({
      boards: [MAIN, ROADMAP],
      tickets: [on(ROADMAP, 1), on(ROADMAP, 2)],
    });
    renderApp('/board');
    const dialog = await openDialog();
    await userEvent.click(await dialog.findByRole('button', { name: 'Select all in Backlog' }));
    expect(dialog.getByRole('button', { name: 'Fetch (2)' })).toBeEnabled();

    server.moveTicket('ARC-0002', MAIN.id);
    changed('ticket');
    expect(await dialog.findByRole('button', { name: 'Fetch (1)' })).toBeEnabled();
    expect(dialog.queryByRole('checkbox', { name: 'ARC-0002 Ticket 2' })).not.toBeInTheDocument();
  });

  it('shows an empty source board and a failed load', async () => {
    const server = boardAdminServer({ boards: [MAIN, ROADMAP, PLANS], tickets: [on(PLANS, 1)] });
    renderApp('/board');
    const dialog = await openDialog();
    expect(await dialog.findByText('No tickets on this board.')).toBeInTheDocument();
    expect(dialog.getByRole('button', { name: 'Fetch (0)' })).toBeDisabled();

    server.api.set('GET /api/v1/cards', (request) => {
      const id = new URL(request.url).searchParams.get('boardId');
      return id === PLANS.id ? problem(404, 'board-not-found', 'gone') : json(200, { items: [] });
    });
    await choose(dialog.getByRole('combobox', { name: 'Source board' }), 'Plans');
    expect(await dialog.findByText('Could not load the tickets.')).toBeInTheDocument();
    expect(dialog.getByRole('button', { name: 'Fetch (0)' })).toBeDisabled();
  });

  it('says so when the source board is deleted while the dialog is open', async () => {
    boardAdminServer({ boards: [MAIN, ROADMAP], tickets: [on(ROADMAP, 1)] });
    renderApp('/board');
    const dialog = await openDialog();
    await dialog.findByRole('checkbox', { name: 'ARC-0001 Ticket 1' });
    await fetch(
      new Request(
        `http://localhost/api/v1/projects/${ROADMAP.projectId}/boards/${ROADMAP.id}?version=1&deleteOpenTickets=true`,
        {
          method: 'DELETE',
        },
      ),
    );
    changed('board');
    expect(await dialog.findByText('No other board in this project.')).toBeInTheDocument();
    expect(dialog.getByRole('button', { name: 'Fetch (0)' })).toBeDisabled();
  });

  it('sends a double click once and cannot be cancelled while sending', async () => {
    const server = boardAdminServer({ boards: [MAIN, ROADMAP], tickets: [on(ROADMAP, 1)] });
    const held = gate();
    const answer = server.api.get(IMPORT);
    server.api.set(IMPORT, async (request) => {
      await held.opened;
      return answer?.(request) ?? problem(404, 'not-found', IMPORT);
    });
    renderApp('/board');
    const dialog = await openDialog();
    await userEvent.click(await dialog.findByRole('checkbox', { name: 'ARC-0001 Ticket 1' }));
    await userEvent.dblClick(dialog.getByRole('button', { name: 'Fetch (1)' }));
    expect(server.api.requests(IMPORT)).toHaveLength(1);

    expect(dialog.getByRole('button', { name: 'Cancel' })).toBeDisabled();
    await userEvent.keyboard('{Escape}');
    expect(screen.getByRole('dialog', { name: TITLE })).toBeInTheDocument();
    held.open();
    expect(await screen.findByText('1 ticket fetched.')).toBeInTheDocument();
  });

  it('asks before a click on the backdrop drops ticks', async () => {
    const server = boardAdminServer({ boards: [MAIN, ROADMAP], tickets: [on(ROADMAP, 1)] });
    renderApp('/board');
    await openDialog();
    const backdrop = backdropOf();
    await userEvent.click(backdrop);
    expect(screen.queryByRole('dialog', { name: TITLE })).not.toBeInTheDocument();

    const again = await openDialog();
    await userEvent.click(await again.findByRole('checkbox', { name: 'ARC-0001 Ticket 1' }));
    await userEvent.click(backdropOf());
    expect(await screen.findByRole('alertdialog', { name: 'Discard input?' })).toBeInTheDocument();
    expect(screen.getByRole('dialog', { name: TITLE })).toBeInTheDocument();
    expect(server.api.requests(IMPORT)).toHaveLength(0);
  });

  it('keeps the dialog on a click on the backdrop while sending', async () => {
    const server = boardAdminServer({ boards: [MAIN, ROADMAP], tickets: [on(ROADMAP, 1)] });
    const held = gate();
    const answer = server.api.get(IMPORT);
    server.api.set(IMPORT, async (request) => {
      await held.opened;
      return answer?.(request) ?? problem(404, 'not-found', IMPORT);
    });
    renderApp('/board');
    const dialog = await openDialog();
    await userEvent.click(await dialog.findByRole('checkbox', { name: 'ARC-0001 Ticket 1' }));
    await userEvent.click(dialog.getByRole('button', { name: 'Fetch (1)' }));
    await userEvent.click(backdropOf());
    expect(screen.getByRole('dialog', { name: TITLE })).toBeInTheDocument();
    expect(screen.queryByRole('alertdialog')).not.toBeInTheDocument();
    held.open();
    expect(await screen.findByText('1 ticket fetched.')).toBeInTheDocument();
  });

  it('closes before the lists refetch, so no empty list shows', async () => {
    const server = boardAdminServer({ boards: [MAIN, ROADMAP], tickets: [on(ROADMAP, 1)] });
    renderApp('/board');
    const dialog = await openDialog();
    await userEvent.click(await dialog.findByRole('checkbox', { name: 'ARC-0001 Ticket 1' }));
    const held = gate();
    const cards = server.api.get('GET /api/v1/cards');
    server.api.set('GET /api/v1/cards', async (request) => {
      await held.opened;
      return cards?.(request) ?? problem(404, 'not-found', 'cards');
    });
    await userEvent.click(dialog.getByRole('button', { name: 'Fetch (1)' }));
    await waitFor(() => {
      expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
    });
    expect(screen.getByText('1 ticket fetched.')).toBeInTheDocument();
    held.open();
  });

  it('says so when the chosen source board is gone and another takes its place', async () => {
    boardAdminServer({ boards: [MAIN, ROADMAP, PLANS], tickets: [on(ROADMAP, 1), on(PLANS, 2)] });
    renderApp('/board');
    const dialog = await openDialog();
    await choose(dialog.getByRole('combobox', { name: 'Source board' }), 'Plans');
    expect(await dialog.findByRole('checkbox', { name: 'ARC-0002 Ticket 2' })).toBeInTheDocument();
    expect(dialog.queryByText(/is gone/)).not.toBeInTheDocument();
    await fetch(
      new Request(
        `http://localhost/api/v1/projects/${PLANS.projectId}/boards/${PLANS.id}?version=1&deleteOpenTickets=true`,
        { method: 'DELETE' },
      ),
    );
    changed('board');
    expect(await dialog.findByText('That board is gone; showing Roadmap.')).toBeInTheDocument();
    expect(await dialog.findByRole('checkbox', { name: 'ARC-0001 Ticket 1' })).not.toBeChecked();
  });

  it('closes on Cancel without sending', async () => {
    const server = boardAdminServer({ boards: [MAIN, ROADMAP], tickets: [on(ROADMAP, 1)] });
    renderApp('/board');
    const dialog = await openDialog();
    await userEvent.click(await dialog.findByRole('checkbox', { name: 'ARC-0001 Ticket 1' }));
    await userEvent.click(dialog.getByRole('button', { name: 'Cancel' }));
    expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
    expect(server.api.requests(IMPORT)).toHaveLength(0);
    expect(screen.getByRole('button', { name: 'Boards' })).toHaveFocus();
  });
});
