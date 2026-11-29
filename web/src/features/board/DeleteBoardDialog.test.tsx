import { act, screen, waitFor, within } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { describe, expect, it } from 'vitest';
import { BOARD_ID, PROJECT_ID, ticket } from '../../test/boardServer';
import { boardAdminServer, boardNumber } from '../../test/boardAdminServer';
import { FakeEventSource } from '../../test/eventSource';
import { problem } from '../../test/fakeApi';
import { renderApp } from '../../test/renderApp';
import { BOARD_CONFLICT_MESSAGE } from './boardMessages';

const DELETE = `DELETE /api/v1/projects/${PROJECT_ID}/boards/${BOARD_ID}`;
const MAIN = boardNumber(1, { id: BOARD_ID, name: 'Main' });
const SECOND = boardNumber(2, { name: 'Roadmap' });

async function openDialog() {
  await userEvent.click(await screen.findByRole('button', { name: 'Boards' }));
  await userEvent.click(screen.getByRole('menuitem', { name: 'Delete board' }));
  return within(await screen.findByRole('alertdialog', { name: 'Delete Main' }));
}

function queryOf(request: Request | undefined, name: string): string | null {
  return new URL(request?.url ?? 'http://none').searchParams.get(name);
}

describe('DeleteBoardDialog', () => {
  it('names the board and its tickets, deletes it and shows the next board', async () => {
    const server = boardAdminServer({
      boards: [MAIN, SECOND],
      tickets: [
        ticket({ number: 1, status: 'done', column: 'done' }),
        ticket({ number: 2, status: 'not-needed', column: 'not-needed' }),
      ],
    });
    renderApp('/board');
    const dialog = await openDialog();
    expect(await dialog.findByText(/for good\?/)).toHaveTextContent(
      'Delete Main of ARC for good? Its 2 tickets go with it. This cannot be undone.',
    );
    // no open ticket means nothing to tick
    expect(dialog.queryByRole('checkbox')).not.toBeInTheDocument();
    await userEvent.click(dialog.getByRole('button', { name: 'Delete board' }));

    await waitFor(() => {
      expect(screen.queryByRole('alertdialog')).not.toBeInTheDocument();
    });
    const [request] = server.api.requests(DELETE);
    expect(queryOf(request, 'version')).toBe('1');
    expect(queryOf(request, 'deleteOpenTickets')).toBe('false');
    expect(await screen.findByText('Board Main deleted with 2 tickets.')).toBeInTheDocument();
    expect(screen.getByRole('combobox', { name: 'Board' })).toHaveDisplayValue('Roadmap');
  });

  it('counts a single ticket in the singular', async () => {
    boardAdminServer({ tickets: [ticket({ number: 1, status: 'done', column: 'done' })] });
    renderApp('/board');
    const dialog = await openDialog();
    expect(await dialog.findByText(/for good\?/)).toHaveTextContent('Its 1 ticket goes with it.');
  });

  it('cannot delete while the tickets are not counted', async () => {
    const server = boardAdminServer();
    server.api.set('GET /api/v1/tickets', () => problem(500, 'internal', 'broken'));
    renderApp('/board');
    const dialog = await openDialog();
    expect(await dialog.findByText('Could not count the tickets.')).toBeInTheDocument();
    expect(dialog.getByRole('button', { name: 'Delete board' })).toBeDisabled();
  });

  it('needs a tick before it takes open tickets along', async () => {
    const server = boardAdminServer({
      boards: [MAIN],
      tickets: [
        ticket({ number: 1 }),
        ticket({ number: 2, status: 'in-progress', column: 'in-progress' }),
        ticket({ number: 3, status: 'done', column: 'done' }),
      ],
    });
    renderApp('/board');
    const dialog = await openDialog();
    expect(await dialog.findByText(/for good\?/)).toHaveTextContent('Its 3 tickets go with it.');
    const remove = dialog.getByRole('button', { name: 'Delete board' });
    expect(remove).toBeDisabled();
    await userEvent.click(dialog.getByRole('checkbox', { name: 'Delete the 2 open tickets too.' }));
    expect(remove).toBeEnabled();
    await userEvent.click(remove);

    await waitFor(() => {
      expect(screen.queryByRole('alertdialog')).not.toBeInTheDocument();
    });
    const [request] = server.api.requests(DELETE);
    expect(queryOf(request, 'deleteOpenTickets')).toBe('true');
    expect(await screen.findByText('Board Main deleted with 3 tickets.')).toBeInTheDocument();
    expect(await screen.findByRole('heading', { name: 'No board yet' })).toBeInTheDocument();
  });

  it('shows the refusal of the daemon', async () => {
    const server = boardAdminServer();
    server.refuseNext(
      'DELETE board',
      problem(422, 'board-has-open-tickets', 'The board still has open tickets: ARC-0001.'),
    );
    renderApp('/board');
    const dialog = await openDialog();
    await userEvent.click(await dialog.findByRole('button', { name: 'Delete board' }));
    expect(await dialog.findByRole('alert')).toHaveTextContent(
      'The board still has open tickets: ARC-0001.',
    );
    expect(screen.getByRole('alertdialog', { name: 'Delete Main' })).toBeInTheDocument();
  });

  it('tells about a change made elsewhere and deletes from the new version', async () => {
    const server = boardAdminServer();
    renderApp('/board');
    const dialog = await openDialog();
    await dialog.findByText(/for good\?/);
    server.bumpElsewhere(BOARD_ID, {});
    await userEvent.click(dialog.getByRole('button', { name: 'Delete board' }));
    expect(await dialog.findByRole('alert')).toHaveTextContent(BOARD_CONFLICT_MESSAGE);

    await userEvent.click(dialog.getByRole('button', { name: 'Delete board' }));
    await waitFor(() => {
      expect(screen.queryByRole('alertdialog')).not.toBeInTheDocument();
    });
    expect(server.boards()).toHaveLength(0);
  });

  it('closes on Cancel and on Escape and deletes nothing', async () => {
    const server = boardAdminServer();
    renderApp('/board');
    const dialog = await openDialog();
    await userEvent.click(dialog.getByRole('button', { name: 'Cancel' }));
    expect(screen.queryByRole('alertdialog')).not.toBeInTheDocument();
    await openDialog();
    await userEvent.keyboard('{Escape}');
    expect(screen.queryByRole('alertdialog')).not.toBeInTheDocument();
    expect(server.api.requests(DELETE)).toHaveLength(0);
  });

  it('starts on Cancel so that a stray Enter deletes nothing', async () => {
    boardAdminServer({ tickets: [ticket({ number: 1, status: 'done', column: 'done' })] });
    renderApp('/board');
    const dialog = await openDialog();
    expect(dialog.getByRole('button', { name: 'Cancel' })).toHaveFocus();
    await dialog.findByText(/for good?/);
    expect(dialog.getByRole('button', { name: 'Cancel' })).toHaveFocus();
  });

  it('starts on Cancel with open tickets too, not on the tick', async () => {
    boardAdminServer({ tickets: [ticket({ number: 1 })] });
    renderApp('/board');
    const dialog = await openDialog();
    expect(await dialog.findByRole('checkbox')).not.toHaveFocus();
    expect(dialog.getByRole('button', { name: 'Cancel' })).toHaveFocus();
  });

  it('drops the tick when the number of open tickets changes under it', async () => {
    const server = boardAdminServer({ tickets: [ticket({ number: 1 })] });
    renderApp('/board');
    const dialog = await openDialog();
    await userEvent.click(
      await dialog.findByRole('checkbox', { name: 'Delete the open ticket too.' }),
    );
    expect(dialog.getByRole('button', { name: 'Delete board' })).toBeEnabled();

    server.addTicket({ number: 2 });
    act(() => {
      FakeEventSource.latest().emit(
        'change',
        { seq: 1, entity: 'ticket', entityId: 'x', op: 'insert', at: 1 },
        '1',
      );
    });
    const again = await dialog.findByRole('checkbox', { name: 'Delete the 2 open tickets too.' });
    expect(again).not.toBeChecked();
    expect(dialog.getByRole('button', { name: 'Delete board' })).toBeDisabled();
    await userEvent.click(again);
    expect(dialog.getByRole('button', { name: 'Delete board' })).toBeEnabled();
  });
});
