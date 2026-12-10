import { act, fireEvent, screen, waitFor, within } from '@testing-library/react';
import type { QueryClient } from '@tanstack/react-query';
import { userEvent } from '@testing-library/user-event';
import { describe, expect, it } from 'vitest';
import { interfaceQuery } from '../../shared/lib/interfaceSettings';
import { pluginKeys, type PluginInstall } from '../../shared/query/plugin';
import { json, problem } from '../../test/fakeApi';
import { renderApp } from '../../test/renderApp';
import {
  claudeAccount,
  pluginAccount,
  pluginStatus,
  setupServer,
  type SetupData,
} from '../../test/setupServer';
import { PLUGIN_LATER_KEY } from './pluginPromptRule';

const INSTALL = 'POST /api/v1/plugin/install';
const PLUGIN = 'GET /api/v1/plugin';
const INSTALL_TITLE = 'Install the Claude plugin';
const UPDATE_TITLE = 'Update the Claude plugin';

const confirmed = () => json(200, { kind: 'session', elevatedUntil: Date.now() + 600_000 });

function installed(
  ...outcomes: { name: string; outcome: PluginInstall['accounts'][number]['outcome'] }[]
): PluginInstall {
  return {
    version: '0.9.0',
    accounts: outcomes.map(({ name, outcome }) => ({
      name,
      folder: `/accounts/${name.toLowerCase()}`,
      outcome,
      problem: outcome === 'failed' ? 'cannot add the marketplace: offline' : null,
    })),
  };
}

// The guide is hidden and the session confirmed, so only the prompt is in play.
function serve(
  overrides: Partial<SetupData> = {},
  settings: Parameters<typeof setupServer>[1] = {},
  routes: Parameters<typeof setupServer>[2] = {},
) {
  return setupServer(
    { accounts: [claudeAccount()], plugin: pluginStatus(pluginAccount()), ...overrides },
    { setupDismissed: true, ...settings },
    { 'GET /api/v1/auth/me': confirmed, ...routes },
  );
}

async function dialog(title = INSTALL_TITLE) {
  return within(await screen.findByRole('dialog', { name: title }));
}

// The page behind the prompt has loaded, so a missing dialog is not just a late one.
async function pageLoaded() {
  expect(await screen.findByRole('heading', { level: 1, name: 'Costs' })).toBeVisible();
}

// The settings are in, so the prompt had what it needs to ask for the plugin.
async function settingsLoaded(queryClient: QueryClient) {
  await waitFor(() => {
    expect(queryClient.getQueryData(interfaceQuery().queryKey)).toBeDefined();
  });
}

function noDialog() {
  expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
}

// The focus is on a control of the dialog, never on the page behind it.
function focusInDialog(title = INSTALL_TITLE) {
  const node = screen.getByRole('dialog', { name: title });
  expect(node).toContainElement(document.activeElement as HTMLElement);
  expect(document.activeElement).not.toBe(document.body);
}

describe('PluginPrompt', () => {
  describe('what it shows', () => {
    it('offers the install with the accounts and their state', async () => {
      serve({
        plugin: pluginStatus(
          pluginAccount(),
          pluginAccount({
            name: 'Work',
            folder: '/accounts/work',
            state: 'current',
            installedVersion: '0.9.0',
          }),
        ),
      });
      renderApp('/costs');
      const prompt = await dialog();
      expect(
        prompt.getByText(
          'NULLRADIX needs its plugin in each Claude account folder to record sessions and give agents its tools.',
        ),
      ).toBeVisible();
      const accounts = within(prompt.getByRole('list', { name: 'Accounts with the plugin' }));
      expect(accounts.getByText('Max')).toBeVisible();
      expect(accounts.getByText('Not installed')).toBeVisible();
      expect(accounts.getByText('Work')).toBeVisible();
      expect(accounts.getByText('Installed 0.9.0')).toBeVisible();
      expect(prompt.getByRole('button', { name: 'Install' })).toBeEnabled();
      expect(prompt.getByRole('button', { name: 'Not now' })).toBeEnabled();
      expect(prompt.getByRole('button', { name: "Don't ask again" })).toBeEnabled();
    });

    it('puts the first focus on Not now, never on Install', async () => {
      serve();
      renderApp('/costs');
      const prompt = await dialog();
      expect(prompt.getByRole('button', { name: 'Not now' })).toHaveFocus();
    });

    it('leaves the focus where a click put it when the dialog renders again', async () => {
      serve();
      const { queryClient } = renderApp('/costs');
      const prompt = await dialog();
      await userEvent.click(prompt.getByText(/needs its plugin in each Claude account folder/));
      const form = screen.getByRole('dialog', { name: INSTALL_TITLE });
      expect(form).toHaveFocus();
      queryClient.setQueryData(pluginKeys.all, pluginStatus(pluginAccount({ problem: 'changed' })));
      await prompt.findByText('changed');
      expect(form).toHaveFocus();
    });

    it('offers the update for an outdated plugin with its version', async () => {
      serve({
        plugin: pluginStatus(pluginAccount({ state: 'outdated', installedVersion: '0.8.1' })),
      });
      renderApp('/costs');
      const prompt = await dialog(UPDATE_TITLE);
      expect(prompt.getByText('Outdated 0.8.1')).toBeVisible();
      expect(prompt.getByRole('button', { name: 'Update' })).toBeVisible();
      expect(prompt.queryByRole('button', { name: 'Install' })).not.toBeInTheDocument();
    });

    it('shows on any page, not only on the board', async () => {
      serve();
      renderApp('/settings');
      expect(await dialog()).toBeDefined();
    });

    it('stays away when every account has the current plugin', async () => {
      serve({
        plugin: pluginStatus(pluginAccount({ state: 'current', installedVersion: '0.9.0' })),
      });
      renderApp('/costs');
      await pageLoaded();
      noDialog();
    });
  });

  describe('when it stays away', () => {
    it('does not show for a stored Do not ask again', async () => {
      const { api } = serve({}, { pluginPromptDismissed: true });
      renderApp('/costs');
      await pageLoaded();
      noDialog();
      expect(api.requests(PLUGIN)).toHaveLength(0);
    });

    it('does not show on the get started page', async () => {
      serve({}, { setupDismissed: false, setupSkipped: ['plugin'] });
      renderApp('/setup');
      expect(await screen.findByRole('heading', { level: 1, name: 'Get started' })).toBeVisible();
      expect(await screen.findByText('2 of 5 done')).toBeVisible();
      noDialog();
    });

    it('leaves the plugin to the open guide', async () => {
      serve({}, { setupDismissed: false });
      renderApp('/costs');
      await pageLoaded();
      // the guide has read the plugin by now
      await waitFor(() => {
        expect(screen.getByRole('link', { name: /Get started/ })).toBeVisible();
      });
      noDialog();
    });

    it('prompts when the guide skipped its plugin step', async () => {
      serve({}, { setupDismissed: false, setupSkipped: ['plugin'] });
      renderApp('/costs');
      expect(await dialog()).toBeDefined();
    });

    it('prompts when the guide is hidden', async () => {
      serve({}, { setupDismissed: true });
      renderApp('/costs');
      expect(await dialog()).toBeDefined();
    });
  });

  describe('decided once per page load', () => {
    // the Settings plugin section shows the cache, so its new row proves the update was read
    async function pluginSection() {
      return within(await screen.findByRole('region', { name: 'Claude plugin' }));
    }

    it('does not open later when an account comes without the plugin', async () => {
      serve({
        plugin: pluginStatus(pluginAccount({ state: 'current', installedVersion: '0.9.0' })),
      });
      const { queryClient } = renderApp('/settings#plugin');
      const section = await pluginSection();
      expect(await section.findByText('Max')).toBeVisible();
      queryClient.setQueryData(
        pluginKeys.all,
        pluginStatus(
          pluginAccount({ state: 'current', installedVersion: '0.9.0' }),
          pluginAccount({ name: 'New', folder: '/accounts/new' }),
        ),
      );
      expect(await section.findByText('New')).toBeVisible();
      noDialog();
    });

    it('does not open later after the plugin state could not be read at load', async () => {
      serve({}, {}, { [PLUGIN]: () => problem(500, 'internal', 'cannot read') });
      const { queryClient } = renderApp('/settings#plugin');
      await pluginSection();
      await waitFor(() => {
        expect(queryClient.getQueryState(pluginKeys.all)?.status).toBe('error');
      });
      queryClient.setQueryData(pluginKeys.all, pluginStatus(pluginAccount()));
      expect(await (await pluginSection()).findByText('Max')).toBeVisible();
      noDialog();
    });

    it('decides on the first page after the guide when it was loaded on the guide', async () => {
      serve({}, { setupDismissed: false, setupSkipped: ['plugin'] });
      const { router } = renderApp('/setup');
      await screen.findByRole('heading', { level: 1, name: 'Get started' });
      expect(await screen.findByText('2 of 5 done')).toBeVisible();
      noDialog();
      await act(async () => {
        await router.navigate('/costs');
      });
      expect(await screen.findByRole('dialog', { name: INSTALL_TITLE })).toBeVisible();
    });
  });

  describe('Not now', () => {
    it('closes, remembers it for the tab session and stays closed after a remount', async () => {
      const { saved } = serve();
      const first = renderApp('/costs');
      const prompt = await dialog();
      await userEvent.click(prompt.getByRole('button', { name: 'Not now' }));
      await waitFor(noDialog);
      expect(window.sessionStorage.getItem(PLUGIN_LATER_KEY)).not.toBeNull();
      expect(saved.patches).toEqual([]);
      first.unmount();
      const { api } = serve();
      const second = renderApp('/costs');
      await pageLoaded();
      await settingsLoaded(second.queryClient);
      noDialog();
      expect(api.requests(PLUGIN)).toHaveLength(0);
    });

    it('is what Escape does before an install', async () => {
      serve();
      renderApp('/costs');
      await dialog();
      await userEvent.keyboard('{Escape}');
      await waitFor(noDialog);
      expect(window.sessionStorage.getItem(PLUGIN_LATER_KEY)).not.toBeNull();
    });
  });

  describe("Don't ask again", () => {
    it('saves pluginPromptDismissed and closes', async () => {
      const { saved } = serve();
      renderApp('/costs');
      const prompt = await dialog();
      await userEvent.click(prompt.getByRole('button', { name: "Don't ask again" }));
      await waitFor(noDialog);
      expect(saved.patches).toEqual([{ pluginPromptDismissed: true }]);
      expect(window.sessionStorage.getItem(PLUGIN_LATER_KEY)).toBeNull();
    });

    it('stays and says so when the setting could not be saved', async () => {
      const { saved } = serve(
        {},
        {},
        {
          'PATCH /api/v1/settings/interface': () =>
            problem(422, 'settings-invalid', 'the setting is not valid'),
        },
      );
      renderApp('/costs');
      const prompt = await dialog();
      await userEvent.click(prompt.getByRole('button', { name: "Don't ask again" }));
      expect(await prompt.findByRole('alert')).toHaveTextContent('the setting is not valid');
      expect(prompt.getByRole('button', { name: "Don't ask again" })).toBeEnabled();
      expect(saved.state().pluginPromptDismissed).toBe(false);
      // the pressed button went disabled for the save: the focus moved to the safe one
      expect(prompt.getByRole('button', { name: 'Not now' })).toHaveFocus();
      await userEvent.keyboard('{Escape}');
      await waitFor(noDialog);
      expect(window.sessionStorage.getItem(PLUGIN_LATER_KEY)).not.toBeNull();
    });

    it('shows the install problem and the save problem together', async () => {
      serve(
        {},
        {},
        {
          [INSTALL]: () => problem(503, 'claude-not-found', 'Claude Code was not found'),
          'PATCH /api/v1/settings/interface': () =>
            problem(422, 'settings-invalid', 'the setting is not valid'),
        },
      );
      renderApp('/costs');
      const prompt = await dialog();
      await userEvent.click(prompt.getByRole('button', { name: 'Install' }));
      await prompt.findByText('Claude Code was not found. Install it, then try again.');
      await userEvent.click(prompt.getByRole('button', { name: "Don't ask again" }));
      await prompt.findByText('the setting is not valid');
      expect(
        prompt.getByText('Claude Code was not found. Install it, then try again.'),
      ).toBeVisible();
      expect(prompt.getAllByRole('alert')).toHaveLength(2);
    });

    it('drops the save problem once a later install works', async () => {
      serve(
        {},
        {},
        {
          [INSTALL]: () => json(200, installed({ name: 'Max', outcome: 'installed' })),
          'PATCH /api/v1/settings/interface': () =>
            problem(422, 'settings-invalid', 'the setting is not valid'),
        },
      );
      renderApp('/costs');
      const prompt = await dialog();
      await userEvent.click(prompt.getByRole('button', { name: "Don't ask again" }));
      await prompt.findByText('the setting is not valid');
      await userEvent.click(prompt.getByRole('button', { name: 'Install' }));
      expect(await prompt.findByRole('button', { name: 'Close' })).toBeVisible();
      expect(prompt.queryByText('the setting is not valid')).not.toBeInTheDocument();
    });
  });

  describe('the install', () => {
    it('runs the install, shows the result per account and the reload line', async () => {
      const { api, data } = serve(
        {
          plugin: pluginStatus(
            pluginAccount(),
            pluginAccount({ name: 'Work', folder: '/accounts/work', state: 'outdated' }),
          ),
        },
        {},
        {
          [INSTALL]: () => {
            data.plugin = pluginStatus(
              pluginAccount({ state: 'current', installedVersion: '0.9.0' }),
              pluginAccount({
                name: 'Work',
                folder: '/accounts/work',
                state: 'current',
                installedVersion: '0.9.0',
              }),
            );
            return json(
              200,
              installed(
                { name: 'Max', outcome: 'installed' },
                { name: 'Work', outcome: 'updated' },
              ),
            );
          },
        },
      );
      renderApp('/costs');
      const prompt = await dialog();
      await userEvent.click(prompt.getByRole('button', { name: 'Install' }));
      const result = within(await prompt.findByRole('list', { name: 'Result per account' }));
      expect(result.getByText('Max')).toBeVisible();
      expect(result.getByText('Installed')).toBeVisible();
      expect(result.getByText('Work')).toBeVisible();
      expect(result.getByText('Updated')).toBeVisible();
      expect(prompt.getByText('Type /reload-plugins in running Claude sessions.')).toBeVisible();
      expect(prompt.getByRole('button', { name: 'Close' })).toHaveFocus();
      expect(prompt.queryByRole('button', { name: 'Not now' })).not.toBeInTheDocument();
      expect(prompt.queryByRole('button', { name: "Don't ask again" })).not.toBeInTheDocument();
      expect(api.requests(INSTALL)).toHaveLength(1);
      // the plugin is current now, yet the result stays under the same title
      await waitFor(() => {
        expect(api.requests(PLUGIN).length).toBeGreaterThan(1);
      });
      expect(screen.getByRole('dialog', { name: INSTALL_TITLE })).toBeVisible();
    });

    it('keeps the update title after the install made every account current', async () => {
      const { data } = serve(
        { plugin: pluginStatus(pluginAccount({ state: 'outdated', installedVersion: '0.8.1' })) },
        {},
        {
          [INSTALL]: () => {
            data.plugin = pluginStatus(
              pluginAccount({ state: 'current', installedVersion: '0.9.0' }),
            );
            return json(200, installed({ name: 'Max', outcome: 'updated' }));
          },
        },
      );
      const { queryClient } = renderApp('/costs');
      const prompt = await dialog(UPDATE_TITLE);
      await userEvent.click(prompt.getByRole('button', { name: 'Update' }));
      await prompt.findByRole('button', { name: 'Close' });
      await waitFor(() => {
        expect(queryClient.getQueryData(pluginKeys.all)).toMatchObject({
          accounts: [{ state: 'current' }],
        });
      });
      expect(screen.getByRole('dialog', { name: UPDATE_TITLE })).toBeVisible();
      expect(screen.queryByRole('dialog', { name: INSTALL_TITLE })).not.toBeInTheDocument();
    });

    it('closes with Close and never asks again in this tab session', async () => {
      const { saved } = serve(
        {},
        {},
        {
          [INSTALL]: () => json(200, installed({ name: 'Max', outcome: 'installed' })),
        },
      );
      renderApp('/costs');
      const prompt = await dialog();
      await userEvent.click(prompt.getByRole('button', { name: 'Install' }));
      await userEvent.click(await prompt.findByRole('button', { name: 'Close' }));
      await waitFor(noDialog);
      expect(saved.patches).toEqual([]);
      expect(window.sessionStorage.getItem(PLUGIN_LATER_KEY)).not.toBeNull();
    });

    it('stays closed after a reload once an install left an account failed', async () => {
      serve({}, {}, { [INSTALL]: () => json(200, installed({ name: 'Max', outcome: 'failed' })) });
      const first = renderApp('/costs');
      const prompt = await dialog();
      await userEvent.click(prompt.getByRole('button', { name: 'Install' }));
      await userEvent.click(await prompt.findByRole('button', { name: 'Close' }));
      await waitFor(noDialog);
      first.unmount();
      // the reload: the plugin still lacks the install, the tab session says later
      const { api } = serve();
      const second = renderApp('/costs');
      await pageLoaded();
      await settingsLoaded(second.queryClient);
      noDialog();
      expect(api.requests(PLUGIN)).toHaveLength(0);
    });

    it('stays closed after Close although an account still lacks the plugin', async () => {
      const { api } = serve(
        {},
        {},
        {
          [INSTALL]: () => json(200, installed({ name: 'Max', outcome: 'failed' })),
        },
      );
      renderApp('/costs');
      const prompt = await dialog();
      await userEvent.click(prompt.getByRole('button', { name: 'Install' }));
      const alert = await prompt.findByRole('alert');
      expect(alert).toHaveTextContent('Max: the plugin was not installed.');
      expect(alert).toHaveTextContent('cannot add the marketplace: offline');
      expect(prompt.queryByText(/reload-plugins/)).not.toBeInTheDocument();
      await userEvent.click(prompt.getByRole('button', { name: 'Close' }));
      await waitFor(noDialog);
      // the plugin state is read again after the install and still says not installed
      await waitFor(() => {
        expect(api.requests(PLUGIN).length).toBeGreaterThan(1);
      });
      noDialog();
    });

    it('says so when the install ran over no account', async () => {
      serve({}, {}, { [INSTALL]: () => json(200, { version: '0.9.0', accounts: [] }) });
      renderApp('/costs');
      const prompt = await dialog();
      await userEvent.click(prompt.getByRole('button', { name: 'Install' }));
      expect(await prompt.findByText('Nothing was installed.')).toBeVisible();
    });

    it('locks the buttons and ignores Escape while it runs', async () => {
      let release: () => void = () => undefined;
      const gate = new Promise<void>((resolve) => {
        release = resolve;
      });
      serve(
        {},
        {},
        {
          [INSTALL]: async () => {
            await gate;
            return json(200, installed({ name: 'Max', outcome: 'installed' }));
          },
        },
      );
      renderApp('/costs');
      const prompt = await dialog();
      await userEvent.click(prompt.getByRole('button', { name: 'Install' }));
      expect(await prompt.findByText('Installing the plugin')).toBeVisible();
      expect(prompt.getByRole('button', { name: 'Install' })).toBeDisabled();
      expect(prompt.getByRole('button', { name: 'Not now' })).toBeDisabled();
      expect(prompt.getByRole('button', { name: "Don't ask again" })).toBeDisabled();
      // the pressed button went disabled, yet the dialog keeps the focus and takes the keys
      focusInDialog();
      await userEvent.keyboard('{Escape}');
      expect(screen.getByRole('dialog', { name: INSTALL_TITLE })).toBeVisible();
      expect(window.sessionStorage.getItem(PLUGIN_LATER_KEY)).toBeNull();
      await userEvent.tab();
      focusInDialog();
      await userEvent.tab({ shift: true });
      focusInDialog();
      release();
      expect(await prompt.findByRole('button', { name: 'Close' })).toHaveFocus();
    });

    it('keeps Shift+Tab inside while it runs with the code field open', async () => {
      let release: () => void = () => undefined;
      const gate = new Promise<void>((resolve) => {
        release = resolve;
      });
      serve(
        {},
        {},
        {
          'GET /api/v1/auth/me': () => json(200, { kind: 'session', elevatedUntil: null }),
          [INSTALL]: async () => {
            await gate;
            return problem(403, 'step-up-required', 'needs a confirmation first');
          },
        },
      );
      renderApp('/costs');
      const prompt = await dialog();
      await prompt.findByLabelText('Confirmation code');
      await userEvent.click(prompt.getByRole('button', { name: 'Install' }));
      await prompt.findByText('Installing the plugin');
      // the dialog itself holds the focus now, and only the code field can take it
      await userEvent.tab({ shift: true });
      expect(prompt.getByLabelText('Confirmation code')).toHaveFocus();
      release();
      await waitFor(() => {
        expect(prompt.queryByText('Installing the plugin')).not.toBeInTheDocument();
      });
      focusInDialog();
    });

    it('closes on Escape as Close does once it is done', async () => {
      serve(
        {},
        {},
        { [INSTALL]: () => json(200, installed({ name: 'Max', outcome: 'installed' })) },
      );
      renderApp('/costs');
      const prompt = await dialog();
      await userEvent.click(prompt.getByRole('button', { name: 'Install' }));
      await prompt.findByRole('button', { name: 'Close' });
      await userEvent.keyboard('{Escape}');
      await waitFor(noDialog);
      expect(window.sessionStorage.getItem(PLUGIN_LATER_KEY)).not.toBeNull();
    });

    it('offers Try again after a failed install', async () => {
      serve(
        {},
        {},
        {
          [INSTALL]: () =>
            problem(500, 'plugin-install-failed', 'cannot install the plugin: disk is full'),
        },
      );
      renderApp('/costs');
      const prompt = await dialog();
      await userEvent.click(prompt.getByRole('button', { name: 'Install' }));
      expect(await prompt.findByText('cannot install the plugin: disk is full')).toBeVisible();
      expect(await prompt.findByRole('button', { name: 'Try again' })).toBeEnabled();
      expect(prompt.getByRole('button', { name: 'Not now' })).toBeEnabled();
      focusInDialog();
    });

    it('explains a missing Claude Code and keeps Install disabled', async () => {
      const { api } = serve(
        {},
        {},
        { [INSTALL]: () => problem(503, 'claude-not-found', 'Claude Code was not found') },
      );
      renderApp('/costs');
      const prompt = await dialog();
      await userEvent.click(prompt.getByRole('button', { name: 'Install' }));
      expect(
        await prompt.findByText('Claude Code was not found. Install it, then try again.'),
      ).toBeVisible();
      await waitFor(() => {
        expect(prompt.getByRole('button', { name: 'Install' })).toBeDisabled();
      });
      expect(api.requests(INSTALL)).toHaveLength(1);
      // the other two ways out stay
      expect(prompt.getByRole('button', { name: 'Not now' })).toBeEnabled();
    });

    it('keeps the focus in the dialog after a missing Claude Code, so Escape is Not now', async () => {
      serve(
        {},
        {},
        { [INSTALL]: () => problem(503, 'claude-not-found', 'Claude Code was not found') },
      );
      renderApp('/costs');
      const prompt = await dialog();
      await userEvent.click(prompt.getByRole('button', { name: 'Install' }));
      await prompt.findByText('Claude Code was not found. Install it, then try again.');
      await waitFor(() => {
        expect(prompt.getByRole('button', { name: 'Not now' })).toHaveFocus();
      });
      await userEvent.tab();
      focusInDialog();
      await userEvent.keyboard('{Escape}');
      await waitFor(noDialog);
      expect(window.sessionStorage.getItem(PLUGIN_LATER_KEY)).not.toBeNull();
    });

    it('does not install twice when a form already refused is submitted', async () => {
      const { api } = serve(
        {},
        {},
        { [INSTALL]: () => problem(503, 'claude-not-found', 'Claude Code was not found') },
      );
      renderApp('/costs');
      const prompt = await dialog();
      await userEvent.click(prompt.getByRole('button', { name: 'Install' }));
      await prompt.findByText('Claude Code was not found. Install it, then try again.');
      // no key reaches the form while Install is disabled, so the submit is sent directly
      fireEvent.submit(screen.getByRole('dialog', { name: INSTALL_TITLE }));
      expect(prompt.queryByText('Installing the plugin')).not.toBeInTheDocument();
      expect(
        prompt.getByText('Claude Code was not found. Install it, then try again.'),
      ).toBeVisible();
      expect(api.requests(INSTALL)).toHaveLength(1);
    });
  });

  describe('the confirmation of the session', () => {
    it('asks for the code, installs after it and shows no switch of the check', async () => {
      let elevatedUntil: number | null = null;
      const { api } = serve(
        {},
        {},
        {
          'GET /api/v1/auth/me': () => json(200, { kind: 'session', elevatedUntil }),
          'POST /api/v1/auth/step-up': () => {
            elevatedUntil = Date.now() + 600_000;
            return json(200, { elevatedUntil });
          },
          [INSTALL]: () =>
            elevatedUntil === null
              ? problem(403, 'step-up-required', 'needs a confirmation first')
              : json(200, installed({ name: 'Max', outcome: 'installed' })),
        },
      );
      renderApp('/costs');
      const prompt = await dialog();
      expect(await prompt.findByLabelText('Confirmation code')).toBeVisible();
      expect(prompt.queryByRole('checkbox')).not.toBeInTheDocument();
      await userEvent.click(prompt.getByRole('button', { name: 'Install' }));
      await waitFor(() => {
        expect(api.requests(INSTALL)).toHaveLength(1);
      });
      await userEvent.type(prompt.getByLabelText('Confirmation code'), 'ABC123');
      await userEvent.click(prompt.getByRole('button', { name: 'Confirm' }));
      expect(await prompt.findByText('Confirmed - install now.')).toBeVisible();
      expect(prompt.queryByLabelText('Confirmation code')).not.toBeInTheDocument();
      // the code field is gone with the focus in it
      focusInDialog();
      await userEvent.click(prompt.getByRole('button', { name: 'Install' }));
      expect(await prompt.findByRole('button', { name: 'Close' })).toBeVisible();
      expect(prompt.getByText('Type /reload-plugins in running Claude sessions.')).toBeVisible();
      expect(api.requests(INSTALL)).toHaveLength(2);
    });

    it('keeps the focus in the dialog after a wrong code, so Escape is Not now', async () => {
      let release: () => void = () => undefined;
      const gate = new Promise<void>((resolve) => {
        release = resolve;
      });
      serve(
        {},
        {},
        {
          'GET /api/v1/auth/me': () => json(200, { kind: 'session', elevatedUntil: null }),
          'POST /api/v1/auth/step-up': async () => {
            await gate;
            return problem(422, 'step-up-code-invalid', 'the code is unknown');
          },
        },
      );
      renderApp('/costs');
      const prompt = await dialog();
      await userEvent.type(await prompt.findByLabelText('Confirmation code'), 'WRONG1');
      const confirm = prompt.getByRole('button', { name: 'Confirm' });
      await userEvent.click(confirm);
      await waitFor(() => {
        expect(confirm).toBeDisabled();
      });
      // the disabled button no longer holds the focus: the dialog does
      await waitFor(() => {
        expect(screen.getByRole('dialog', { name: INSTALL_TITLE })).toHaveFocus();
      });
      release();
      await prompt.findByRole('alert');
      focusInDialog();
      await userEvent.keyboard('{Escape}');
      await waitFor(noDialog);
      expect(window.sessionStorage.getItem(PLUGIN_LATER_KEY)).not.toBeNull();
    });

    it('shows no code field to a confirmed session', async () => {
      serve();
      renderApp('/costs');
      const prompt = await dialog();
      expect(prompt.getByRole('button', { name: 'Install' })).toBeEnabled();
      expect(prompt.queryByLabelText('Confirmation code')).not.toBeInTheDocument();
    });

    it('does not submit the install when the code is entered with Enter', async () => {
      const { api } = serve(
        {},
        {},
        {
          'GET /api/v1/auth/me': () => json(200, { kind: 'session', elevatedUntil: null }),
          'POST /api/v1/auth/step-up': () =>
            problem(422, 'step-up-code-invalid', 'the code is unknown'),
        },
      );
      renderApp('/costs');
      const prompt = await dialog();
      await userEvent.type(await prompt.findByLabelText('Confirmation code'), 'ABC123{Enter}');
      await waitFor(() => {
        expect(api.requests('POST /api/v1/auth/step-up')).toHaveLength(1);
      });
      expect(api.requests(INSTALL)).toHaveLength(0);
    });
  });
});
