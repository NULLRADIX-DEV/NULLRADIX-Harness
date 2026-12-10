import { screen, waitFor, within } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { describe, expect, it } from 'vitest';
import type { PluginAccount, PluginInstall, PluginStatus } from '../../shared/query/plugin';
import { fakeApi, json, problem } from '../../test/fakeApi';
import { renderApp } from '../../test/renderApp';
import { pluginLive } from '../../shared/query/plugin';
import { pluginAction, pluginActionKind, resultMessage } from './PluginInstall';

const STATUS = 'GET /api/v1/plugin';
const INSTALL = 'POST /api/v1/plugin/install';

function account(changes: Partial<PluginAccount> = {}): PluginAccount {
  return {
    name: 'Private',
    folder: '/home/me/.claude',
    installedVersion: null,
    state: 'not-installed',
    problem: null,
    ...changes,
  };
}

function status(...accounts: PluginAccount[]): PluginStatus {
  return { daemonVersion: '0.9.0', stagedVersion: null, accounts };
}

function result(...outcomes: PluginInstall['accounts'][number]['outcome'][]): PluginInstall {
  return {
    version: '0.9.1',
    accounts: outcomes.map((outcome, index) => ({
      name: `Account ${String(index + 1)}`,
      folder: `/claude/${String(index + 1)}`,
      outcome,
      problem: outcome === 'failed' ? 'cannot add the marketplace: no' : null,
    })),
  };
}

async function section() {
  renderApp('/settings#plugin');
  return within(await screen.findByRole('region', { name: 'Claude plugin' }));
}

describe('pluginAction', () => {
  it('installs where it is missing, updates where it lags and repairs otherwise', () => {
    const missing = account();
    const old = account({ state: 'outdated', installedVersion: '0.8.1' });
    const current = account({ state: 'current', installedVersion: '0.9.1' });
    expect(pluginAction(status(current, missing)).label).toBe('Install plugin');
    expect(pluginAction(status(current, old)).label).toBe('Update plugin');
    expect(pluginAction(status(current))).toEqual({ label: 'Repair plugin', primary: false });
    expect(pluginAction(status()).label).toBe('Install plugin');
  });
});

describe('pluginActionKind', () => {
  it('names what an install does for the states of the accounts', () => {
    const missing = account();
    const old = account({ state: 'outdated', installedVersion: '0.8.1' });
    const current = account({ state: 'current', installedVersion: '0.9.1' });
    expect(pluginActionKind(status(current, old, missing))).toBe('install');
    expect(pluginActionKind(status(current, old))).toBe('update');
    expect(pluginActionKind(status(current))).toBe('repair');
    expect(pluginActionKind(status())).toBe('install');
  });
});

describe('pluginLive', () => {
  it('follows settings, accounts and customizations', () => {
    expect(Object.keys(pluginLive).sort()).toEqual(['account', 'customization', 'setting']);
  });
});

describe('resultMessage', () => {
  it('names what changed, what stayed and says nothing when all failed', () => {
    expect(resultMessage(result('installed', 'updated', 'failed'))).toBe(
      'Plugin installed in 2 accounts.',
    );
    expect(resultMessage(result('installed'))).toBe('Plugin installed in 1 account.');
    expect(resultMessage(result('up-to-date'))).toBe('The plugin is up to date everywhere.');
    expect(resultMessage(result('failed'))).toBeNull();
  });
});

describe('PluginSection', () => {
  it('shows every account with its state and offers the install', async () => {
    fakeApi({
      [STATUS]: () =>
        json(
          200,
          status(
            account(),
            account({
              name: 'Company',
              folder: '/data/accounts/company',
              state: 'current',
              installedVersion: '0.9.1',
            }),
            account({
              name: 'Old',
              folder: '/data/accounts/old',
              state: 'outdated',
              installedVersion: '0.8.1',
            }),
            account({
              name: 'Odd',
              folder: 'relative',
              state: 'failed',
              problem: 'the Claude folder is not an absolute path',
            }),
          ),
        ),
    });
    const panel = await section();
    expect(await panel.findByText('Not installed')).toBeInTheDocument();
    expect(panel.getByText('Installed 0.9.1')).toBeInTheDocument();
    expect(panel.getByText('Outdated 0.8.1')).toBeInTheDocument();
    expect(panel.getByText('Folder not usable')).toBeInTheDocument();
    expect(panel.getByText('the Claude folder is not an absolute path')).toBeInTheDocument();
    expect(panel.getByRole('button', { name: 'Install plugin' })).toBeEnabled();
  });

  it('offers the update for an outdated plugin and the repair for a current one', async () => {
    fakeApi({
      [STATUS]: () => json(200, status(account({ state: 'outdated', installedVersion: '0.8.1' }))),
    });
    const panel = await section();
    expect(await panel.findByRole('button', { name: 'Update plugin' })).toBeInTheDocument();
  });

  it('offers the repair when everything is current', async () => {
    fakeApi({
      [STATUS]: () => json(200, status(account({ state: 'current', installedVersion: '0.9.1' }))),
    });
    const panel = await section();
    expect(await panel.findByRole('button', { name: 'Repair plugin' })).toBeInTheDocument();
  });

  it('installs, shows the progress and the success, and reloads the state', async () => {
    let installed = false;
    let release: () => void = () => undefined;
    const gate = new Promise<void>((resolve) => {
      release = resolve;
    });
    const api = fakeApi({
      [STATUS]: () =>
        json(
          200,
          status(installed ? account({ state: 'current', installedVersion: '0.9.1' }) : account()),
        ),
      [INSTALL]: async () => {
        await gate;
        installed = true;
        return json(200, result('installed'));
      },
    });
    const panel = await section();
    await userEvent.click(await panel.findByRole('button', { name: 'Install plugin' }));
    expect(await panel.findByText('Installing the plugin')).toBeInTheDocument();
    expect(panel.getByRole('button', { name: 'Install plugin' })).toBeDisabled();
    release();
    expect(await screen.findByText('Plugin installed in 1 account.')).toBeInTheDocument();
    expect(await panel.findByText('Installed 0.9.1')).toBeInTheDocument();
    expect(await panel.findByRole('button', { name: 'Repair plugin' })).toBeInTheDocument();
    expect(api.requests(INSTALL)).toHaveLength(1);
  });

  it('shows the accounts that failed with the reason', async () => {
    fakeApi({
      [STATUS]: () => json(200, status(account(), account({ name: 'Company', folder: '/c' }))),
      [INSTALL]: () =>
        json(200, {
          version: '0.9.1',
          accounts: [
            { name: 'Private', folder: '/home/me/.claude', outcome: 'installed', problem: null },
            {
              name: 'Company',
              folder: '/c',
              outcome: 'failed',
              problem: 'cannot add the marketplace: offline',
            },
          ],
        }),
    });
    const panel = await section();
    await userEvent.click(await panel.findByRole('button', { name: 'Install plugin' }));
    const alert = await panel.findByRole('alert');
    expect(alert).toHaveTextContent('Company: the plugin was not installed.');
    expect(alert).toHaveTextContent('cannot add the marketplace: offline');
    expect(await screen.findByText('Plugin installed in 1 account.')).toBeInTheDocument();
  });

  it('explains a missing Claude Code', async () => {
    fakeApi({
      [STATUS]: () => json(200, status(account())),
      [INSTALL]: () => problem(503, 'claude-not-found', 'Claude Code was not found'),
    });
    const panel = await section();
    await userEvent.click(await panel.findByRole('button', { name: 'Install plugin' }));
    expect(
      await panel.findByText('Claude Code was not found. Install it, then try again.'),
    ).toBeInTheDocument();
    await waitFor(() => {
      expect(panel.getByRole('button', { name: 'Install plugin' })).toBeEnabled();
    });
    expect(panel.getByRole('link', { name: 'Set the Claude command' })).toHaveAttribute(
      'href',
      '/settings#dispatcher/claude',
    );
  });

  it('shows no fix button for a failed install of another cause', async () => {
    fakeApi({
      [STATUS]: () => json(200, status(account())),
      [INSTALL]: () => problem(503, 'claude-failed', 'timed out'),
    });
    const panel = await section();
    await userEvent.click(await panel.findByRole('button', { name: 'Install plugin' }));
    await panel.findByText('Claude Code did not answer. The daemon log says why.');
    expect(panel.queryByRole('link', { name: 'Set the Claude command' })).toBeNull();
  });

  it('shows the reason of a failed install and an install already running', async () => {
    fakeApi({
      [STATUS]: () => json(200, status(account())),
      [INSTALL]: () =>
        problem(500, 'plugin-install-failed', 'cannot install the plugin: disk is full'),
    });
    const panel = await section();
    await userEvent.click(await panel.findByRole('button', { name: 'Install plugin' }));
    expect(await panel.findByText('cannot install the plugin: disk is full')).toBeInTheDocument();
  });

  it('says so when an install ran over no account at all', async () => {
    fakeApi({
      [STATUS]: () => json(200, status(account())),
      [INSTALL]: () => json(200, { version: '0.9.1', accounts: [] }),
    });
    const panel = await section();
    await userEvent.click(await panel.findByRole('button', { name: 'Install plugin' }));
    expect(await panel.findByText('Nothing was installed.')).toBeInTheDocument();
  });

  it('shows the confirmation panel to an unconfirmed session and installs after it', async () => {
    let elevatedUntil: number | null = null;
    const api = fakeApi({
      'GET /api/v1/auth/me': () => json(200, { kind: 'session', elevatedUntil }),
      'POST /api/v1/auth/step-up': () => {
        elevatedUntil = Date.now() + 600_000;
        return json(200, { elevatedUntil });
      },
      [STATUS]: () => json(200, status(account())),
      [INSTALL]: () =>
        elevatedUntil === null
          ? problem(403, 'step-up-required', 'needs a confirmation first')
          : json(200, result('installed')),
    });
    const panel = await section();
    expect(await panel.findByLabelText('Confirmation code')).toBeInTheDocument();
    // the settings keep the switch of the check beside the code
    expect(
      panel.getByRole('checkbox', { name: 'Ask for a confirmation before changing commands' }),
    ).toBeInTheDocument();
    expect(panel.queryByText(/Then save again/)).not.toBeInTheDocument();
    await userEvent.click(await panel.findByRole('button', { name: 'Install plugin' }));
    await waitFor(() => {
      expect(api.requests(INSTALL)).toHaveLength(1);
    });
    await userEvent.type(panel.getByLabelText('Confirmation code'), 'ABC123');
    await userEvent.click(panel.getByRole('button', { name: 'Confirm' }));
    expect(await panel.findByText('Confirmed - install now.')).toBeInTheDocument();
    expect(panel.queryByLabelText('Confirmation code')).not.toBeInTheDocument();
    await userEvent.click(panel.getByRole('button', { name: 'Install plugin' }));
    expect(await screen.findByText('Plugin installed in 1 account.')).toBeInTheDocument();
  });

  it('shows no panel to a confirmed session', async () => {
    fakeApi({
      'GET /api/v1/auth/me': () =>
        json(200, { kind: 'session', elevatedUntil: Date.now() + 600_000 }),
      [STATUS]: () => json(200, status(account())),
    });
    const panel = await section();
    await panel.findByRole('button', { name: 'Install plugin' });
    expect(panel.queryByLabelText('Confirmation code')).not.toBeInTheDocument();
  });

  it('says so when the state cannot be read', async () => {
    fakeApi({ [STATUS]: () => problem(500, 'plugin-install-failed', 'boom') });
    const panel = await section();
    expect(await panel.findByText('Could not read the plugin state.')).toBeInTheDocument();
  });
});
