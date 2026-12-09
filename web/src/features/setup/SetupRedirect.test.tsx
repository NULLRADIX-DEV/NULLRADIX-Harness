import { screen, waitFor } from '@testing-library/react';
import { describe, expect, it } from 'vitest';
import { board } from '../../test/boardServer';
import { gate } from '../../test/gate';
import { json, problem } from '../../test/fakeApi';
import { renderApp } from '../../test/renderApp';
import { setupServer } from '../../test/setupServer';

describe('the index route', () => {
  it('sends a new install, without a board and with the guide shown, to the guide', async () => {
    setupServer();
    const { router } = renderApp('/');
    expect(await screen.findByRole('heading', { level: 1, name: 'Get started' })).toBeVisible();
    expect(router.state.location.pathname).toBe('/setup');
  });

  it('sends a person who hid the guide to the board', async () => {
    setupServer({}, { setupDismissed: true });
    const { router } = renderApp('/');
    expect(await screen.findByRole('heading', { level: 1, name: 'Board' })).toBeVisible();
    expect(router.state.location.pathname).toBe('/board');
  });

  it('sends a person with a board to the board, guide or not', async () => {
    setupServer({ boards: [board()] });
    const { router } = renderApp('/');
    await waitFor(() => {
      expect(router.state.location.pathname).toBe('/board');
    });
  });

  it('does not redirect a deep link', async () => {
    setupServer();
    const { router } = renderApp('/board?ticket=ARC-0001');
    expect(await screen.findByRole('heading', { level: 1, name: 'Board' })).toBeVisible();
    expect(router.state.location.pathname).toBe('/board');
    expect(
      screen.queryByRole('heading', { level: 1, name: 'Get started' }),
    ).not.toBeInTheDocument();
  });

  it('does not redirect any other page either', async () => {
    setupServer();
    const { router } = renderApp('/inbox');
    expect(await screen.findByRole('heading', { level: 1, name: 'Inbox' })).toBeVisible();
    expect(router.state.location.pathname).toBe('/inbox');
  });

  it('shows nothing and stays on the root until the boards and the settings are known', async () => {
    const held = gate();
    setupServer(
      {},
      {},
      {
        'GET /api/v1/boards': async () => {
          await held.opened;
          return json(200, { items: [] });
        },
      },
    );
    const { router } = renderApp('/');
    await waitFor(() => {
      expect(document.querySelector('.shell-sidebar')).not.toBeNull();
    });
    expect(router.state.location.pathname).toBe('/');
    expect(screen.queryByRole('heading', { level: 1 })).not.toBeInTheDocument();
    held.open();
    expect(await screen.findByRole('heading', { level: 1, name: 'Get started' })).toBeVisible();
  });

  it('goes to the board when the boards cannot be read', async () => {
    setupServer({}, {}, { 'GET /api/v1/boards': () => problem(500, 'internal', 'boom') });
    const { router } = renderApp('/');
    await waitFor(() => {
      expect(router.state.location.pathname).toBe('/board');
    });
  });

  it('goes to the board when the settings cannot be read', async () => {
    setupServer(
      {},
      {},
      { 'GET /api/v1/settings/interface': () => problem(500, 'internal', 'boom') },
    );
    const { router } = renderApp('/');
    await waitFor(() => {
      expect(router.state.location.pathname).toBe('/board');
    });
  });
});
