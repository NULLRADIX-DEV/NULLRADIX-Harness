import { screen, waitFor } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { describe, expect, it } from 'vitest';
import { chooseBoard } from '../../test/boardPick';
import { board, boardServer, entry, ticket } from '../../test/boardServer';
import { problem } from '../../test/fakeApi';
import { renderApp } from '../../test/renderApp';
import { BOARD_STORAGE_KEY } from '../board/boardChoice';

const OTHER_BOARD = '0190a0b0-0000-7000-8000-0000000000b2';
const OTHER_PROJECT = '0190a0b0-0000-7000-8000-000000000002';

describe('OpenLinkPage', () => {
  it('opens a linked ticket on its own board', async () => {
    const other = board({
      id: OTHER_BOARD,
      projectId: OTHER_PROJECT,
      projectKey: 'OPS',
      name: 'Ops',
    });
    boardServer({
      boards: [board(), other],
      entries: [entry(ticket()), entry(ticket({ boardId: OTHER_BOARD, key: 'OPS-0007' }))],
    });
    window.localStorage.setItem(BOARD_STORAGE_KEY, board().id);
    const view = renderApp('/open/ticket/OPS-0007', { history: 'browser' });
    expect(await screen.findByRole('button', { name: 'Board' })).toHaveTextContent('Ops');
    expect(await screen.findByRole('dialog', { name: 'Ticket OPS-0007' })).toBeInTheDocument();
    await waitFor(() => {
      expect(window.location.search).toBe('?ticket=OPS-0007');
    });
    expect(window.location.pathname).toBe('/board');
    // the link only visits; the board chosen before stays chosen
    expect(window.localStorage.getItem(BOARD_STORAGE_KEY)).toBe(board().id);
    await userEvent.click(screen.getByRole('button', { name: 'Close' }));
    expect(screen.getByRole('button', { name: 'Board' })).toHaveTextContent('Ops');
    view.unmount();
    renderApp('/board');
    expect(await screen.findByRole('button', { name: 'Board' })).toHaveTextContent('Main');
  });

  it('ends the visit when a board is chosen', async () => {
    const other = board({
      id: OTHER_BOARD,
      projectId: OTHER_PROJECT,
      projectKey: 'OPS',
      name: 'Ops',
    });
    boardServer({
      boards: [board(), other],
      entries: [entry(ticket()), entry(ticket({ boardId: OTHER_BOARD, key: 'OPS-0007' }))],
    });
    renderApp('/open/ticket/OPS-0007', { history: 'browser' });
    const picker = await screen.findByRole('button', { name: 'Board' });
    await waitFor(() => {
      expect(picker).toHaveTextContent('Ops');
    });
    // the board chosen is the one already saved; the choice itself stays
    await chooseBoard(picker, 'Main');
    expect(picker).toHaveTextContent('Main');
    expect(window.localStorage.getItem(BOARD_STORAGE_KEY)).toBe(board().id);
  });

  it('says so when the linked ticket does not exist', async () => {
    const { api } = boardServer({ entries: [entry(ticket())] });
    api.set('GET /api/v1/tickets/ARC-0999', () => problem(404, 'ticket-not-found', 'gone'));
    renderApp('/open/ticket/ARC-0999');
    expect(await screen.findByRole('alert')).toHaveTextContent('This ticket no longer exists.');
  });

  it('opens a linked question on the questions page', async () => {
    boardServer({ entries: [entry(ticket())] });
    renderApp('/open/question/ARC-Q0007', { history: 'browser' });
    await waitFor(() => {
      expect(window.location.pathname).toBe('/questions');
    });
    expect(window.location.search).toBe('?question=ARC-Q0007');
  });

  it('leads nowhere for an unknown kind or a malformed key', async () => {
    boardServer({ entries: [entry(ticket())] });
    for (const path of [
      '/open/doc/ARC-0001',
      '/open/ticket/arc-0001',
      '/open/ticket/ARC-Q0001',
      '/open/question/ARC-0001',
    ]) {
      const view = renderApp(path);
      expect(
        await screen.findByRole('heading', { name: 'This link leads nowhere' }),
      ).toBeInTheDocument();
      view.unmount();
    }
  });
});
