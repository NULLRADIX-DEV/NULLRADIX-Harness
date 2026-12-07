import { screen, waitFor, within } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { boardServer, entry, ticket } from '../../test/boardServer';
import { interfaceServer, json, problem } from '../../test/fakeApi';
import { renderApp } from '../../test/renderApp';

afterEach(() => {
  vi.restoreAllMocks();
});

async function setup(seed: Parameters<typeof interfaceServer>[0] = {}) {
  const server = interfaceServer(seed);
  const board = boardServer({
    entries: [entry(ticket({ number: 1, title: 'A rather long card title' }))],
  });
  for (const [route, handler] of Object.entries(server.routes)) board.api.set(route, handler);
  const view = renderApp('/board');
  await screen.findByText('A rather long card title');
  return { view, server, board };
}

function columns() {
  const node = document.querySelector('.db-columns');
  if (node === null) throw new Error('no columns');
  return node;
}

describe('card density', () => {
  it('starts comfortable and switches from the header, kept on the daemon', async () => {
    const user = userEvent.setup();
    const { view, server } = await setup();
    expect(columns()).toHaveAttribute('data-density', 'comfortable');
    const group = screen.getByRole('radiogroup', { name: 'Card density' });
    expect(within(group).getByRole('radio', { name: 'Comfortable' })).toBeChecked();
    await user.click(within(group).getByRole('radio', { name: 'Compact' }));
    expect(columns()).toHaveAttribute('data-density', 'compact');
    await waitFor(() => {
      expect(server.patches).toEqual([{ density: 'compact' }]);
    });
    expect(screen.getByText('A rather long card title')).toHaveAttribute(
      'title',
      'A rather long card title',
    );
    view.unmount();
    renderApp('/board');
    await screen.findByText('A rather long card title');
    await waitFor(() => {
      expect(columns()).toHaveAttribute('data-density', 'compact');
    });
    await user.click(screen.getByRole('radio', { name: 'Comfortable' }));
    expect(columns()).toHaveAttribute('data-density', 'comfortable');
    await waitFor(() => {
      expect(server.state().density).toBe('comfortable');
    });
  });

  it('shows what the daemon saved, and no longer keeps it in the browser', async () => {
    await setup({ density: 'compact', saved: true });
    await waitFor(() => {
      expect(columns()).toHaveAttribute('data-density', 'compact');
    });
    expect(window.localStorage.getItem('nullradix-density')).toBeNull();
  });

  it('toggles with the D key and lists the shortcut under Board', async () => {
    const user = userEvent.setup();
    await setup();
    await user.keyboard('d');
    expect(columns()).toHaveAttribute('data-density', 'compact');
    await user.keyboard('d');
    expect(columns()).toHaveAttribute('data-density', 'comfortable');
    await user.keyboard('?');
    const board = await screen.findByRole('region', { name: 'Board' });
    expect(within(board).getByText('Switch between comfortable and compact cards')).toBeVisible();
    expect(within(board).getByText('Edit the title of the focused card')).toBeVisible();
  });

  it('puts the choice back when the daemon refuses it', async () => {
    const user = userEvent.setup();
    const { board } = await setup();
    board.api.set('PATCH /api/v1/settings/interface', () =>
      problem(422, 'settings-invalid', 'refused'),
    );
    await user.click(screen.getByRole('radio', { name: 'Compact' }));
    await waitFor(() => {
      expect(columns()).toHaveAttribute('data-density', 'comfortable');
    });
    expect(screen.getByRole('radio', { name: 'Comfortable' })).toBeChecked();
  });

  it('works when the storage refuses reading and writing', async () => {
    const user = userEvent.setup();
    vi.spyOn(Storage.prototype, 'setItem').mockImplementation(() => {
      throw new Error('blocked');
    });
    vi.spyOn(Storage.prototype, 'getItem').mockImplementation(() => {
      throw new Error('blocked');
    });
    await setup();
    expect(columns()).toHaveAttribute('data-density', 'comfortable');
    await user.click(screen.getByRole('radio', { name: 'Compact' }));
    expect(columns()).toHaveAttribute('data-density', 'compact');
  });

  it('reads comfortable while the daemon is not answering', async () => {
    const board = boardServer({
      entries: [entry(ticket({ number: 1, title: 'A rather long card title' }))],
    });
    board.api.set('GET /api/v1/settings/interface', () => json(500, {}));
    renderApp('/board');
    await screen.findByText('A rather long card title');
    expect(columns()).toHaveAttribute('data-density', 'comfortable');
  });
});
