import { act, screen, waitFor, within } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { describe, expect, it } from 'vitest';
import { board } from '../../test/boardServer';
import { FakeEventSource } from '../../test/eventSource';
import { json, problem } from '../../test/fakeApi';
import { renderApp } from '../../test/renderApp';
import {
  CLAUDE_ID,
  claudeAccount,
  linkedBoard,
  loginOf,
  pluginAccount,
  pluginStatus,
  setupServer,
} from '../../test/setupServer';

async function steps() {
  return within(await screen.findByRole('region', { name: 'Setup steps' }));
}

async function step(title: string) {
  const list = await steps();
  return within(await list.findByRole('listitem', { name: title }));
}

const ACCOUNT_STEP = 'Connect an account';
const PLUGIN_STEP = 'Install the Claude plugin';
const BOARD_STEP = 'Create a project and a board';
const REPOSITORY_STEP = 'Link a repository';
const THEME_STEP = 'Pick a look';

function currentPlugin() {
  return pluginStatus(pluginAccount({ state: 'current', installedVersion: '0.9.0' }));
}

describe('SetupPage', () => {
  it('lists the five steps of a fresh install with their explanations', async () => {
    setupServer();
    renderApp('/setup');
    expect(await screen.findByRole('heading', { level: 1, name: 'Get started' })).toBeVisible();
    const list = await steps();
    const titles = (await list.findAllByRole('heading', { level: 2 })).map((h) => h.textContent);
    expect(titles).toEqual([ACCOUNT_STEP, PLUGIN_STEP, BOARD_STEP, REPOSITORY_STEP, THEME_STEP]);
    const board = await step(BOARD_STEP);
    expect(
      board.getByText(
        'A board holds the tickets of a project. The first board creates its project too.',
      ),
    ).toBeVisible();
    expect(await screen.findByText('0 of 5 done')).toBeVisible();
    expect(screen.getByRole('progressbar', { name: 'Setup steps done' })).toHaveAttribute(
      'aria-valuenow',
      '0',
    );
    expect(screen.queryByText('All set')).not.toBeInTheDocument();
  });

  it('sends each step to the place the plan names', async () => {
    setupServer({ boards: [board({ id: '0190a0b0-0000-7000-8000-0000000000b9' })] });
    renderApp('/setup');
    const account = await step(ACCOUNT_STEP);
    expect(account.getByRole('link', { name: 'Open accounts' })).toHaveAttribute(
      'href',
      '/settings#accounts',
    );
    const theme = await step(THEME_STEP);
    expect(theme.getByRole('link', { name: 'Choose a theme' })).toHaveAttribute(
      'href',
      '/settings#themes',
    );
    const repository = await step(REPOSITORY_STEP);
    expect(await repository.findByRole('link', { name: 'Link repository' })).toHaveAttribute(
      'href',
      '/board?board=0190a0b0-0000-7000-8000-0000000000b9&repository=1',
    );
  });

  it('sends the board step to the new board dialog', async () => {
    setupServer();
    const { router } = renderApp('/setup');
    const board = await step(BOARD_STEP);
    const link = await board.findByRole('link', { name: 'New board' });
    expect(link).toHaveAttribute('href', '/board?newBoard=1');
    await userEvent.click(link);
    await waitFor(() => {
      expect(router.state.location.pathname).toBe('/board');
    });
  });

  it('offers Log in when the usage is on and no account is logged in', async () => {
    setupServer(
      { accounts: [claudeAccount()], usage: { enabled: true, items: [loginOf(false)] } },
      { claudeUsage: true },
    );
    renderApp('/setup');
    const account = await step(ACCOUNT_STEP);
    expect(await account.findByRole('link', { name: 'Log in' })).toHaveAttribute(
      'href',
      '/settings#accounts',
    );
    expect(account.getByText('To do')).toBeVisible();
  });

  it('does not ask for the logins while the usage setting is off', async () => {
    const { api } = setupServer({
      accounts: [claudeAccount()],
      usage: { enabled: true, items: [loginOf(false)] },
    });
    renderApp('/setup');
    const account = await step(ACCOUNT_STEP);
    expect(await account.findByText('Done')).toBeVisible();
    expect(api.requests('GET /api/v1/accounts/usage')).toHaveLength(0);
  });

  it('shows done steps without actions and counts them', async () => {
    setupServer({
      accounts: [claudeAccount()],
      plugin: currentPlugin(),
      boards: [linkedBoard()],
    });
    renderApp('/setup');
    expect(await screen.findByText('4 of 5 done')).toBeVisible();
    for (const title of [ACCOUNT_STEP, PLUGIN_STEP, BOARD_STEP, REPOSITORY_STEP]) {
      const done = await step(title);
      expect(done.getByText('Done')).toBeVisible();
      expect(done.queryByRole('link')).not.toBeInTheDocument();
      expect(done.queryByRole('button')).not.toBeInTheDocument();
    }
    expect(screen.queryByText('All set')).not.toBeInTheDocument();
  });

  it('says all set once every step is done or left out, with a way to the board', async () => {
    setupServer(
      {
        accounts: [claudeAccount()],
        plugin: currentPlugin(),
        boards: [linkedBoard()],
      },
      { setupSkipped: ['theme'] },
    );
    renderApp('/setup');
    expect(await screen.findByRole('heading', { name: 'All set' })).toBeVisible();
    expect(screen.getByText('5 of 5 done')).toBeVisible();
    expect(screen.getByRole('link', { name: 'Go to the board' })).toHaveAttribute('href', '/board');
    expect((await step(THEME_STEP)).getByText('Skipped')).toBeVisible();
  });

  it('opens even when the guide was hidden', async () => {
    setupServer({}, { setupDismissed: true });
    renderApp('/setup');
    expect(await screen.findByRole('heading', { level: 1, name: 'Get started' })).toBeVisible();
    expect(await screen.findByText('0 of 5 done')).toBeVisible();
  });

  describe('skipping', () => {
    it('writes the step into the skipped list and shows it skipped', async () => {
      const { saved } = setupServer();
      renderApp('/setup');
      const plugin = await step(PLUGIN_STEP);
      await userEvent.click(await plugin.findByRole('button', { name: 'Skip' }));
      await waitFor(() => {
        expect(saved.patches).toEqual([{ setupSkipped: ['plugin'] }]);
      });
      expect(await plugin.findByText('Skipped')).toBeVisible();
      expect(plugin.queryByRole('button', { name: 'Skip' })).not.toBeInTheDocument();
      expect(await screen.findByText('1 of 5 done')).toBeVisible();
    });

    it('keeps the earlier skips in the list it writes', async () => {
      const { saved } = setupServer({}, { setupSkipped: ['plugin'] });
      renderApp('/setup');
      const board = await step(BOARD_STEP);
      await userEvent.click(await board.findByRole('button', { name: 'Skip' }));
      await waitFor(() => {
        expect(saved.patches).toEqual([{ setupSkipped: ['plugin', 'board'] }]);
      });
    });

    it('lets the person keep the look', async () => {
      const { saved } = setupServer();
      renderApp('/setup');
      const theme = await step(THEME_STEP);
      await userEvent.click(await theme.findByRole('button', { name: 'Keep this look' }));
      await waitFor(() => {
        expect(saved.patches).toEqual([{ setupSkipped: ['theme'] }]);
      });
      expect(await theme.findByText('Skipped')).toBeVisible();
    });

    it('has no Skip on the account step', async () => {
      setupServer();
      renderApp('/setup');
      const account = await step(ACCOUNT_STEP);
      await account.findByText('To do');
      expect(account.queryByRole('button', { name: /skip/i })).not.toBeInTheDocument();
    });

    it('says so when the skip could not be saved', async () => {
      setupServer(
        {},
        {},
        {
          'PATCH /api/v1/settings/interface': () =>
            problem(422, 'settings-invalid', 'the setting is not valid'),
        },
      );
      renderApp('/setup');
      const plugin = await step(PLUGIN_STEP);
      await userEvent.click(await plugin.findByRole('button', { name: 'Skip' }));
      expect(await screen.findByRole('alert')).toHaveTextContent('the setting is not valid');
      expect(await plugin.findByRole('button', { name: 'Skip' })).toBeVisible();
    });
  });

  describe('hiding the guide', () => {
    it('writes the dismissal and goes to the board', async () => {
      const { saved } = setupServer();
      const { router } = renderApp('/setup');
      await userEvent.click(await screen.findByRole('button', { name: 'Hide this guide' }));
      await waitFor(() => {
        expect(router.state.location.pathname).toBe('/board');
      });
      expect(saved.patches).toEqual([{ setupDismissed: true }]);
    });

    it('stays and says so when the dismissal could not be saved', async () => {
      setupServer(
        {},
        {},
        { 'PATCH /api/v1/settings/interface': () => problem(500, 'internal', 'boom') },
      );
      const { router } = renderApp('/setup');
      await userEvent.click(await screen.findByRole('button', { name: 'Hide this guide' }));
      expect(await screen.findByRole('alert')).toHaveTextContent(
        'Could not save the change. Try again.',
      );
      expect(router.state.location.pathname).toBe('/setup');
    });
  });

  describe('the Codex CLI', () => {
    const codexCli = (changes: Record<string, unknown>) => ({
      status: 'found',
      version: '0.162.1',
      outdated: false,
      minimum: '0.162.0',
      reason: null,
      ...changes,
    });
    const codexAccount = () => claudeAccount({ kind: 'codex' });

    it('shows the version found on the account step', async () => {
      setupServer(
        { accounts: [codexAccount()] },
        {},
        {
          'GET /api/v1/agents/codex': () => json(200, codexCli({})),
        },
      );
      renderApp('/setup');
      const account = await step(ACCOUNT_STEP);
      expect(await account.findByText('Codex CLI 0.162.1 found.')).toBeVisible();
      expect(account.getByText('Done')).toBeVisible();
    });

    it('notes an old version', async () => {
      setupServer(
        { accounts: [codexAccount()] },
        {},
        {
          'GET /api/v1/agents/codex': () =>
            json(200, codexCli({ version: '0.150.0', outdated: true })),
        },
      );
      renderApp('/setup');
      const account = await step(ACCOUNT_STEP);
      expect(
        await account.findByText(
          'Codex CLI 0.150.0 found, older than 0.162.0 - update it with codex update.',
        ),
      ).toBeVisible();
    });

    it('leads to the Codex command when the CLI is not found', async () => {
      setupServer(
        { accounts: [codexAccount()] },
        {},
        {
          'GET /api/v1/agents/codex': () =>
            json(200, codexCli({ status: 'not-found', version: null })),
        },
      );
      renderApp('/setup');
      const account = await step(ACCOUNT_STEP);
      expect(
        await account.findByText('Codex CLI not found - install it or set its command.'),
      ).toBeVisible();
      expect(account.getByRole('link', { name: 'Set the Codex command' })).toHaveAttribute(
        'href',
        '/settings#dispatcher/claude',
      );
      expect(account.getByText('To do')).toBeVisible();
    });

    it('asks nothing without an enabled Codex account', async () => {
      const { api } = setupServer(
        { accounts: [claudeAccount()] },
        {},
        {
          'GET /api/v1/agents/codex': () =>
            json(200, codexCli({ status: 'not-found', version: null })),
        },
      );
      renderApp('/setup');
      const account = await step(ACCOUNT_STEP);
      expect(await account.findByText('Done')).toBeVisible();
      expect(account.queryByText(/Codex CLI/)).not.toBeInTheDocument();
      expect(api.requests('GET /api/v1/agents/codex')).toHaveLength(0);
    });

    it('does not stop the step when the CLI cannot be read', async () => {
      setupServer(
        { accounts: [codexAccount()] },
        {},
        {
          'GET /api/v1/agents/codex': () => problem(500, 'internal', 'boom'),
        },
      );
      renderApp('/setup');
      const account = await step(ACCOUNT_STEP);
      expect(await account.findByText('Done')).toBeVisible();
      expect(account.queryByText(/Codex CLI/)).not.toBeInTheDocument();
    });
  });

  describe('the plugin step', () => {
    it('installs in place and turns done', async () => {
      const { api, data } = setupServer(
        { accounts: [claudeAccount()] },
        {},
        {
          'GET /api/v1/auth/me': () =>
            json(200, { kind: 'session', elevatedUntil: Date.now() + 600_000 }),
          'POST /api/v1/plugin/install': () => {
            data.plugin = currentPlugin();
            return json(200, {
              version: '0.9.0',
              accounts: [{ name: 'Max', folder: '/accounts/max', outcome: 'installed' }],
            });
          },
        },
      );
      data.plugin = pluginStatus(pluginAccount());
      renderApp('/setup');
      const plugin = await step(PLUGIN_STEP);
      expect(await plugin.findByText('1 account of 1 without the current plugin.')).toBeVisible();
      await userEvent.click(await plugin.findByRole('button', { name: 'Install plugin' }));
      expect(await plugin.findByText('Done')).toBeVisible();
      expect(api.requests('POST /api/v1/plugin/install')).toHaveLength(1);
      // the toast outlives the step, which has no install button any more
      expect(await screen.findByText('Plugin installed in 1 account.')).toBeVisible();
      expect(plugin.queryByRole('button', { name: /plugin/ })).not.toBeInTheDocument();
    });

    it('offers the update for an outdated plugin', async () => {
      setupServer({
        plugin: pluginStatus(pluginAccount({ state: 'outdated', installedVersion: '0.8.0' })),
      });
      renderApp('/setup');
      const plugin = await step(PLUGIN_STEP);
      expect(await plugin.findByRole('button', { name: 'Update plugin' })).toBeVisible();
    });

    it('asks for the confirmation of the session before it installs', async () => {
      let elevatedUntil: number | null = null;
      const { api, data } = setupServer(
        {},
        {},
        {
          'GET /api/v1/auth/me': () => json(200, { kind: 'session', elevatedUntil }),
          'POST /api/v1/auth/step-up': () => {
            elevatedUntil = Date.now() + 600_000;
            return json(200, { elevatedUntil });
          },
          'POST /api/v1/plugin/install': () => {
            if (elevatedUntil === null) {
              return problem(403, 'step-up-required', 'needs a confirmation first');
            }
            data.plugin = currentPlugin();
            return json(200, {
              version: '0.9.0',
              accounts: [{ name: 'Max', folder: '/accounts/max', outcome: 'installed' }],
            });
          },
        },
      );
      data.plugin = pluginStatus(pluginAccount());
      renderApp('/setup');
      const plugin = await step(PLUGIN_STEP);
      expect(await plugin.findByLabelText('Confirmation code')).toBeVisible();
      await userEvent.click(await plugin.findByRole('button', { name: 'Install plugin' }));
      await waitFor(() => {
        expect(api.requests('POST /api/v1/plugin/install')).toHaveLength(1);
      });
      await userEvent.type(plugin.getByLabelText('Confirmation code'), 'ABC123');
      await userEvent.click(plugin.getByRole('button', { name: 'Confirm' }));
      expect(await plugin.findByText('Confirmed - install now.')).toBeVisible();
      await userEvent.click(plugin.getByRole('button', { name: 'Install plugin' }));
      expect(await plugin.findByText('Done')).toBeVisible();
    });

    it('offers the confirmation but not the switch that turns the check off', async () => {
      const { data } = setupServer();
      data.plugin = pluginStatus(pluginAccount());
      renderApp('/setup');
      const plugin = await step(PLUGIN_STEP);
      expect(await plugin.findByLabelText('Confirmation code')).toBeVisible();
      expect(plugin.getByRole('button', { name: 'Confirm' })).toBeVisible();
      // the switch is a checkbox by role; it stays in the settings
      expect(plugin.queryByRole('checkbox')).not.toBeInTheDocument();
      expect(
        plugin.queryByText('Ask for a confirmation before changing commands'),
      ).not.toBeInTheDocument();
    });

    it('shows the problems of the install as the settings do', async () => {
      const { data } = setupServer(
        {},
        {},
        {
          'GET /api/v1/auth/me': () =>
            json(200, { kind: 'session', elevatedUntil: Date.now() + 600_000 }),
          'POST /api/v1/plugin/install': () =>
            problem(503, 'claude-not-found', 'Claude Code was not found'),
        },
      );
      data.plugin = pluginStatus(pluginAccount());
      renderApp('/setup');
      const plugin = await step(PLUGIN_STEP);
      await userEvent.click(await plugin.findByRole('button', { name: 'Install plugin' }));
      expect(
        await plugin.findByText('Claude Code was not found. Install it, then try again.'),
      ).toBeVisible();
      expect(plugin.getByRole('link', { name: 'Set the Claude command' })).toHaveAttribute(
        'href',
        '/settings#dispatcher/claude',
      );
      expect(plugin.getByText('To do')).toBeVisible();
    });

    it('keeps the failed accounts in view while the step is open', async () => {
      const { data } = setupServer(
        {},
        {},
        {
          'GET /api/v1/auth/me': () =>
            json(200, { kind: 'session', elevatedUntil: Date.now() + 600_000 }),
          'POST /api/v1/plugin/install': () =>
            json(200, {
              version: '0.9.0',
              accounts: [
                {
                  name: 'Max',
                  folder: '/accounts/max',
                  outcome: 'failed',
                  problem: 'cannot add the marketplace: offline',
                },
              ],
            }),
        },
      );
      data.plugin = pluginStatus(pluginAccount());
      renderApp('/setup');
      const plugin = await step(PLUGIN_STEP);
      await userEvent.click(await plugin.findByRole('button', { name: 'Install plugin' }));
      const alert = await plugin.findByRole('alert');
      expect(alert).toHaveTextContent('Max: the plugin was not installed.');
      expect(alert).toHaveTextContent('cannot add the marketplace: offline');
    });
  });

  describe('live data', () => {
    it('turns the board step done when another window creates a board', async () => {
      const { data } = setupServer();
      renderApp('/setup');
      const boards = await step(BOARD_STEP);
      expect(await boards.findByText('To do')).toBeVisible();
      await waitFor(() => {
        expect(FakeEventSource.instances).not.toHaveLength(0);
      });
      data.boards = [board()];
      act(() => {
        FakeEventSource.latest().emit(
          'change',
          { seq: 3, entity: 'board', entityId: board().id, op: 'create', at: 2 },
          '3',
        );
      });
      expect(await boards.findByText('Done')).toBeVisible();
      expect(await screen.findByText('1 of 5 done')).toBeVisible();
    });

    it('turns the theme step done when another window chooses a theme', async () => {
      const { data } = setupServer();
      renderApp('/setup');
      const theme = await step(THEME_STEP);
      expect(await theme.findByText('To do')).toBeVisible();
      await waitFor(() => {
        expect(FakeEventSource.instances).not.toHaveLength(0);
      });
      data.active = 'dark';
      act(() => {
        FakeEventSource.latest().emit(
          'change',
          { seq: 4, entity: 'setting', entityId: 'theme', op: 'update', at: 2 },
          '4',
        );
      });
      expect(await theme.findByText('Done')).toBeVisible();
    });

    it('turns the account step done when an account is added', async () => {
      const { data } = setupServer();
      renderApp('/setup');
      const account = await step(ACCOUNT_STEP);
      expect(await account.findByText('To do')).toBeVisible();
      await waitFor(() => {
        expect(FakeEventSource.instances).not.toHaveLength(0);
      });
      data.accounts = [claudeAccount()];
      act(() => {
        FakeEventSource.latest().emit(
          'change',
          { seq: 5, entity: 'account', entityId: CLAUDE_ID, op: 'create', at: 2 },
          '5',
        );
      });
      expect(await account.findByText('Done')).toBeVisible();
    });
  });

  describe('a check that fails', () => {
    it('shows the step open with the error and asks again on Try again', async () => {
      let broken = true;
      setupServer(
        {},
        {},
        {
          'GET /api/v1/boards': () =>
            broken ? problem(500, 'internal', 'boom') : json(200, { items: [board()] }),
        },
      );
      renderApp('/setup');
      const boards = await step(BOARD_STEP);
      expect(await boards.findByText('Could not read the boards.')).toBeVisible();
      expect(boards.getByText('Not checked')).toBeVisible();
      expect(boards.queryByText('Done')).not.toBeInTheDocument();
      broken = false;
      const [retry] = boards.getAllByRole('button', { name: 'Try again' });
      if (!retry) throw new Error('no retry button');
      await userEvent.click(retry);
      expect(await boards.findByText('Done')).toBeVisible();
    });
  });
});
