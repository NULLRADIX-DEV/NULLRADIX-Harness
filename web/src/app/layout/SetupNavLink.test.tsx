import { act, screen, waitFor, within } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { describe, expect, it } from 'vitest';
import { FakeEventSource } from '../../test/eventSource';
import { board } from '../../test/boardServer';
import { renderApp } from '../../test/renderApp';
import {
  claudeAccount,
  linkedBoard,
  pluginAccount,
  pluginStatus,
  setupServer,
} from '../../test/setupServer';

function main() {
  return within(screen.getByRole('navigation', { name: 'Main navigation' }));
}

describe('the Get started entry of the sidebar', () => {
  it('leads the navigation with the number of steps to do', async () => {
    setupServer();
    renderApp('/inbox');
    const link = await main().findByRole('link', { name: 'Get started' });
    expect(link).toHaveAttribute('href', '/setup');
    // the count grows as the readings come in
    await waitFor(() => {
      expect(link.querySelector('.nav-count')).toHaveTextContent(/^5$/);
    });
    expect(link).toHaveAccessibleDescription('5 steps to do');
    expect(main().getAllByRole('link')[0]).toBe(link);
  });

  it('stands beside the Guide entry, each with its own link', async () => {
    setupServer();
    renderApp('/inbox');
    const setup = await main().findByRole('link', { name: 'Get started' });
    const guide = main().getByRole('link', { name: 'Guide' });
    expect(setup).toHaveAttribute('href', '/setup');
    expect(guide).toHaveAttribute('href', '/guide');
    expect(main().getAllByRole('link', { name: /^Get started|^Guide$/ })).toHaveLength(2);
  });

  it('counts only the steps that are neither done nor left out', async () => {
    setupServer({ accounts: [claudeAccount()], boards: [board()] }, { setupSkipped: ['theme'] });
    renderApp('/inbox');
    const link = await main().findByRole('link', { name: 'Get started' });
    // the link shows with the first answer; the count follows the others
    await waitFor(() => {
      expect(link.querySelector('.nav-count')).toHaveTextContent(/^2$/);
    });
    expect(link).toHaveAccessibleDescription('2 steps to do');
  });

  it('says step in the singular for the last one', async () => {
    const current = pluginAccount({ state: 'current', installedVersion: '0.9.0' });
    setupServer({
      accounts: [claudeAccount()],
      plugin: pluginStatus(current),
      boards: [linkedBoard()],
    });
    renderApp('/inbox');
    const link = await main().findByRole('link', { name: 'Get started' });
    await waitFor(() => {
      expect(link).toHaveAccessibleDescription('1 step to do');
    });
    expect(link.querySelector('.nav-count')).toHaveTextContent(/^1$/);
  });

  it('opens the guide', async () => {
    setupServer();
    const { router } = renderApp('/inbox');
    await userEvent.click(await main().findByRole('link', { name: 'Get started' }));
    expect(router.state.location.pathname).toBe('/setup');
    expect(await screen.findByRole('heading', { level: 1, name: 'Get started' })).toBeVisible();
  });

  it('is marked as the open page on the guide itself', async () => {
    setupServer();
    renderApp('/setup');
    expect(await main().findByRole('link', { name: 'Get started' })).toHaveAttribute(
      'aria-current',
      'page',
    );
  });

  it('is not there once the guide was hidden, and the guide reads nothing', async () => {
    // the plugin prompt reads the plugin on its own unless it was switched off
    const { api } = setupServer({}, { setupDismissed: true, pluginPromptDismissed: true });
    renderApp('/inbox');
    expect(await screen.findByRole('heading', { level: 1, name: 'Inbox' })).toBeVisible();
    await main().findByRole('link', { name: 'Settings' });
    expect(main().queryByRole('link', { name: 'Get started' })).not.toBeInTheDocument();
    expect(api.requests('GET /api/v1/plugin')).toHaveLength(0);
    expect(api.requests('GET /api/v1/accounts')).toHaveLength(0);
  });

  it('is not there when no step is left open', async () => {
    const current = pluginAccount({ state: 'current', installedVersion: '0.9.0' });
    setupServer({
      accounts: [claudeAccount()],
      plugin: pluginStatus(current),
      boards: [linkedBoard()],
      active: 'dark',
    });
    renderApp('/inbox');
    await main().findByRole('link', { name: 'Settings' });
    await waitFor(() => {
      expect(main().queryByRole('link', { name: 'Get started' })).not.toBeInTheDocument();
    });
  });

  it('is not there while the first reading is on its way', () => {
    setupServer();
    renderApp('/inbox');
    expect(main().queryByRole('link', { name: 'Get started' })).not.toBeInTheDocument();
  });

  it('goes when the last open step is done in another window', async () => {
    const current = pluginAccount({ state: 'current', installedVersion: '0.9.0' });
    const { data } = setupServer({
      accounts: [claudeAccount()],
      plugin: pluginStatus(current),
      boards: [linkedBoard()],
    });
    renderApp('/inbox');
    expect(await main().findByRole('link', { name: 'Get started' })).toBeVisible();
    await waitFor(() => {
      expect(FakeEventSource.instances).not.toHaveLength(0);
    });
    data.active = 'dark';
    act(() => {
      FakeEventSource.latest().emit(
        'change',
        { seq: 3, entity: 'setting', entityId: 'theme', op: 'update', at: 2 },
        '3',
      );
    });
    await waitFor(() => {
      expect(main().queryByRole('link', { name: 'Get started' })).not.toBeInTheDocument();
    });
  });

  it('comes back when the guide is shown again', async () => {
    const { saved } = setupServer({}, { setupDismissed: true });
    renderApp('/inbox');
    await main().findByRole('link', { name: 'Settings' });
    expect(main().queryByRole('link', { name: 'Get started' })).not.toBeInTheDocument();
    saved.saveElsewhere({ setupDismissed: false });
    await waitFor(() => {
      expect(FakeEventSource.instances).not.toHaveLength(0);
    });
    act(() => {
      FakeEventSource.latest().emit(
        'change',
        { seq: 3, entity: 'setting', entityId: 'interface', op: 'update', at: 2 },
        '3',
      );
    });
    expect(await main().findByRole('link', { name: 'Get started' })).toBeVisible();
  });
});
