import { screen, waitFor, within } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { describe, expect, it } from 'vitest';
import { board, BOARD_ID, entry, boardServer, ticket } from '../../test/boardServer';
import { problem } from '../../test/fakeApi';
import { gate } from '../../test/gate';
import { renderApp } from '../../test/renderApp';
import { choose } from '../../test/select';
import type { Ticket } from '../tickets/queries';
import { OTHER_REPOSITORY } from './MoveTicketDialog';

const KEY = 'ARC-0001';
const REPO = '0190a0b0-0000-7000-8000-0000000000e1';
const OTHER_REPO = '0190a0b0-0000-7000-8000-0000000000e2';
const MAIN = board({ id: BOARD_ID, name: 'Main', repositoryId: REPO });
const ROADMAP = board({
  id: '0190a0b0-0000-7000-8000-0000000000b2',
  name: 'Roadmap',
  repositoryId: REPO,
});
const PLANS = board({
  id: '0190a0b0-0000-7000-8000-0000000000b3',
  name: 'Plans',
  repositoryId: OTHER_REPO,
});
const OPS = board({
  id: '0190a0b0-0000-7000-8000-0000000000b9',
  projectId: '0190a0b0-0000-7000-8000-000000000002',
  projectKey: 'OPS',
  name: 'Ops',
  repositoryId: REPO,
});

function serve(overrides: Partial<Ticket> = {}, boards = [MAIN, ROADMAP, PLANS, OPS]) {
  const server = boardServer({
    boards,
    entries: [
      entry(ticket({ title: 'Show the board', ...overrides })),
      entry(ticket({ number: 2, title: 'Serve the API' })),
    ],
  });
  return server;
}

async function openPanel() {
  const backlog = await screen.findByRole('region', { name: 'Backlog' });
  await userEvent.click(await within(backlog).findByRole('button', { name: /ARC-0001/ }));
  const panel = await screen.findByRole('dialog', { name: `Ticket ${KEY}` });
  await within(panel).findByRole('textbox', { name: 'Title' });
  return within(panel);
}

async function openMove() {
  const panel = await openPanel();
  const button = await waitFor(() => {
    const found = panel.getByRole('button', { name: 'Move to board' });
    expect(found).toBeEnabled();
    return found;
  });
  await userEvent.click(button);
  return within(await screen.findByRole('dialog', { name: `Move ${KEY} to another board` }));
}

describe('Move a ticket from its panel', () => {
  it('offers only the other boards of the ticket project', async () => {
    serve();
    renderApp('/board');
    const dialog = await openMove();

    await userEvent.click(dialog.getByRole('combobox', { name: 'Board' }));
    const options = (await screen.findAllByRole('option')).map((option) => option.textContent);
    expect(options).toEqual(['Roadmap', 'Plans']);
    expect(screen.getByRole('option', { name: 'Plans' })).not.toHaveAttribute('aria-disabled');
  });

  it('disables boards of another repository for a started ticket and picks the first free one', async () => {
    serve({ branch: 'ticket/arc-0001' }, [MAIN, PLANS, ROADMAP]);
    renderApp('/board');
    const dialog = await openMove();

    const select = dialog.getByRole('combobox', { name: 'Board' });
    expect(select).toHaveTextContent('Roadmap');
    await userEvent.click(select);
    expect(screen.getByRole('option', { name: `Plans - ${OTHER_REPOSITORY}` })).toHaveAttribute(
      'aria-disabled',
      'true',
    );
    expect(screen.getByRole('option', { name: 'Roadmap' })).not.toHaveAttribute('aria-disabled');
  });

  it('says so when the project has no other board', async () => {
    serve({}, [MAIN]);
    renderApp('/board');
    const dialog = await openMove();

    expect(dialog.getByText('No other board in this project.')).toBeInTheDocument();
    expect(dialog.queryByRole('button', { name: 'Move' })).not.toBeInTheDocument();
    await userEvent.click(dialog.getByRole('button', { name: 'Close' }));
    expect(screen.queryByRole('dialog', { name: /^Move / })).not.toBeInTheDocument();
  });

  it('cancels with Escape and sends nothing', async () => {
    const server = serve();
    renderApp('/board');
    await openMove();

    await userEvent.keyboard('{Escape}');
    await waitFor(() => {
      expect(screen.queryByRole('dialog', { name: /^Move / })).not.toBeInTheDocument();
    });
    expect(screen.getByRole('dialog', { name: `Ticket ${KEY}` })).toBeInTheDocument();
    expect(server.api.requests(`PATCH /api/v1/tickets/${KEY}`)).toHaveLength(0);
  });

  it('moves the ticket, closes the panel, leaves the board and opens it on the other board', async () => {
    const server = serve();
    renderApp('/board');
    const dialog = await openMove();

    await choose(dialog.getByRole('combobox', { name: 'Board' }), 'Plans');
    await userEvent.click(dialog.getByRole('button', { name: 'Move' }));

    expect(await screen.findByText(`${KEY} moved to Plans.`)).toBeInTheDocument();
    const sent = (await server.api
      .requests(`PATCH /api/v1/tickets/${KEY}`)[0]
      ?.clone()
      .json()) as unknown;
    expect(sent).toEqual({ boardId: PLANS.id, version: 1 });
    await waitFor(() => {
      expect(screen.queryByRole('dialog', { name: `Ticket ${KEY}` })).not.toBeInTheDocument();
    });
    const backlog = screen.getByRole('region', { name: 'Backlog' });
    await waitFor(() => {
      expect(within(backlog).queryByRole('button', { name: /ARC-0001/ })).not.toBeInTheDocument();
    });
    expect(within(backlog).getByRole('button', { name: /ARC-0002/ })).toBeInTheDocument();

    await userEvent.click(screen.getByRole('button', { name: 'Open' }));
    expect(await screen.findByRole('dialog', { name: `Ticket ${KEY}` })).toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Board' })).toHaveTextContent('ARC / Plans');
    const shown = await screen.findByRole('region', { name: 'Backlog' });
    expect(within(shown).getByRole('button', { name: /ARC-0001/ })).toBeInTheDocument();
    expect(within(shown).queryByRole('button', { name: /ARC-0002/ })).not.toBeInTheDocument();
    expect(server.entries.get(KEY)?.ticket.boardId).toBe(PLANS.id);
  });

  it('keeps the panel and shows the refusal of a started ticket', async () => {
    const server = serve({ branch: 'ticket/arc-0001' });
    server.api.set(`PATCH /api/v1/tickets/${KEY}`, () =>
      problem(422, 'ticket-worktree-other-repository', 'ARC-0001 runs in another repository.'),
    );
    renderApp('/board');
    const dialog = await openMove();
    await userEvent.click(dialog.getByRole('button', { name: 'Move' }));

    expect(await screen.findByText('ARC-0001 runs in another repository.')).toBeInTheDocument();
    expect(screen.queryByRole('dialog', { name: /^Move / })).not.toBeInTheDocument();
    expect(screen.getByRole('dialog', { name: `Ticket ${KEY}` })).toBeInTheDocument();
    expect(screen.queryByText(/moved to/)).not.toBeInTheDocument();
  });

  it('keeps the panel and offers the conflict choice when the ticket changed', async () => {
    const server = serve();
    server.api.set(`PATCH /api/v1/tickets/${KEY}`, () =>
      problem(409, 'version-conflict', 'the ticket changed'),
    );
    renderApp('/board');
    const dialog = await openMove();
    await userEvent.click(dialog.getByRole('button', { name: 'Move' }));

    expect(await screen.findByRole('alertdialog', { name: 'Save conflict' })).toBeInTheDocument();
    expect(screen.queryByRole('dialog', { name: /^Move / })).not.toBeInTheDocument();
    expect(screen.getByRole('dialog', { name: `Ticket ${KEY}` })).toBeInTheDocument();
    expect(screen.queryByText(/moved to/)).not.toBeInTheDocument();
  });

  it('moves on a second try after Load current', async () => {
    const server = serve();
    renderApp('/board');
    const dialog = await openMove();
    server.bumpElsewhere(KEY, { title: 'Changed elsewhere' });
    await userEvent.click(dialog.getByRole('button', { name: 'Move' }));

    const choice = within(await screen.findByRole('alertdialog', { name: 'Save conflict' }));
    await userEvent.click(await choice.findByRole('button', { name: 'Load current' }));
    await userEvent.click(await screen.findByRole('button', { name: 'Move to board' }));
    await userEvent.click(
      within(await screen.findByRole('dialog', { name: `Move ${KEY} to another board` })).getByRole(
        'button',
        { name: 'Move' },
      ),
    );
    expect(await screen.findByText(`${KEY} moved to Roadmap.`)).toBeInTheDocument();
    expect(server.entries.get(KEY)?.ticket.boardId).toBe(ROADMAP.id);
  });

  it('keeps the move on Keep mine and then toasts and closes the panel', async () => {
    const server = serve();
    renderApp('/board');
    const dialog = await openMove();
    server.bumpElsewhere(KEY, { title: 'Changed elsewhere' });
    await userEvent.click(dialog.getByRole('button', { name: 'Move' }));

    const choice = within(await screen.findByRole('alertdialog', { name: 'Save conflict' }));
    await waitFor(() => {
      expect(choice.getByRole('button', { name: 'Keep mine' })).toBeEnabled();
    });
    expect(screen.queryByText(/moved to/)).not.toBeInTheDocument();
    await userEvent.click(choice.getByRole('button', { name: 'Keep mine' }));

    expect(await screen.findByText(`${KEY} moved to Roadmap.`)).toBeInTheDocument();
    await waitFor(() => {
      expect(screen.queryByRole('dialog', { name: `Ticket ${KEY}` })).not.toBeInTheDocument();
    });
    const sent = (await server.api
      .requests(`PATCH /api/v1/tickets/${KEY}`)
      .at(-1)
      ?.clone()
      .json()) as unknown;
    expect(sent).toEqual({ boardId: ROADMAP.id, version: 2 });
    expect(server.entries.get(KEY)?.ticket.boardId).toBe(ROADMAP.id);
  });

  it('is disabled while a text tab has a draft', async () => {
    serve();
    renderApp('/board');
    const panel = await openPanel();
    await waitFor(() => {
      expect(panel.getByRole('button', { name: 'Move to board' })).toBeEnabled();
    });

    await userEvent.click(panel.getByRole('tab', { name: /Plan/ }));
    await userEvent.click(
      within(panel.getByRole('tabpanel')).getByRole('button', { name: 'Edit' }),
    );
    await userEvent.type(await panel.findByRole('textbox', { name: 'Plan' }), 'Step one');
    expect(panel.getByRole('button', { name: 'Move to board' })).toBeDisabled();
  });

  it('blocks Cancel, Move and Escape while the move is saving', async () => {
    const server = serve();
    const held = gate();
    const patch = server.api.get(`PATCH /api/v1/tickets/${KEY}`);
    server.api.set(`PATCH /api/v1/tickets/${KEY}`, async (request) => {
      await held.opened;
      return patch ? patch(request) : problem(500, 'internal', 'no route');
    });
    renderApp('/board');
    const dialog = await openMove();
    await userEvent.click(dialog.getByRole('button', { name: 'Move' }));

    await waitFor(() => {
      expect(dialog.getByRole('button', { name: 'Move' })).toBeDisabled();
    });
    expect(dialog.getByRole('button', { name: 'Cancel' })).toBeDisabled();
    await userEvent.keyboard('{Escape}');
    expect(screen.getByRole('dialog', { name: /^Move / })).toBeInTheDocument();

    held.open();
    expect(await screen.findByText(`${KEY} moved to Roadmap.`)).toBeInTheDocument();
  });

  it('treats boards without a repository as the same repository for a started ticket', async () => {
    const bare = board({ id: BOARD_ID, name: 'Main' });
    const bareRoadmap = board({ id: ROADMAP.id, name: 'Roadmap' });
    serve({ branch: 'ticket/arc-0001' }, [bare, PLANS, bareRoadmap]);
    renderApp('/board');
    const dialog = await openMove();

    await userEvent.click(dialog.getByRole('combobox', { name: 'Board' }));
    expect(screen.getByRole('option', { name: 'Roadmap' })).not.toHaveAttribute('aria-disabled');
    expect(screen.getByRole('option', { name: `Plans - ${OTHER_REPOSITORY}` })).toHaveAttribute(
      'aria-disabled',
      'true',
    );
  });

  it('describes the disabled button by its hint', async () => {
    serve();
    renderApp('/board');
    const panel = await openPanel();
    await waitFor(() => {
      expect(panel.getByRole('button', { name: 'Move to board' })).toBeEnabled();
    });
    await userEvent.type(panel.getByRole('textbox', { name: 'Title' }), ' more');
    expect(panel.getByRole('button', { name: 'Move to board' })).toHaveAccessibleDescription(
      'Save or discard your changes first',
    );
  });

  it('is disabled while the title has a draft', async () => {
    const server = serve();
    renderApp('/board');
    const panel = await openPanel();
    await waitFor(() => {
      expect(panel.getByRole('button', { name: 'Move to board' })).toBeEnabled();
    });

    await userEvent.type(panel.getByRole('textbox', { name: 'Title' }), ' more');
    expect(panel.getByRole('button', { name: 'Move to board' })).toBeDisabled();
    expect(panel.getByText('Save or discard your changes first')).toBeInTheDocument();
    expect(server.api.requests(`PATCH /api/v1/tickets/${KEY}`)).toHaveLength(0);
  });

  it('is disabled until the boards are known', async () => {
    const server = serve();
    const held = gate();
    const boards = server.api.get('GET /api/v1/boards');
    server.api.set('GET /api/v1/boards', async (request) => {
      await held.opened;
      return boards ? boards(request) : problem(500, 'internal', 'no boards');
    });
    renderApp(`/board?ticket=${KEY}`);
    const panel = within(await screen.findByRole('dialog', { name: `Ticket ${KEY}` }));
    await panel.findByRole('textbox', { name: 'Title' });
    expect(panel.getByRole('button', { name: 'Move to board' })).toBeDisabled();

    held.open();
    await waitFor(() => {
      expect(panel.getByRole('button', { name: 'Move to board' })).toBeEnabled();
    });
  });
});
