import { act, screen, waitFor, within } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { describe, expect, it } from 'vitest';
import { FakeEventSource } from '../../test/eventSource';
import { fakeApi, json, problem, type Handler } from '../../test/fakeApi';
import { renderApp } from '../../test/renderApp';
import { choose } from '../../test/select';
import {
  CODEX_LOGIN_BUSY_MESSAGE,
  CONFLICT_MESSAGE,
  LIMIT_MESSAGE,
  LOCKED_CAUSE,
  DATABASE_FAILED,
  LOCKED_REMEDY,
  REASONS,
  STORE_UNREACHABLE,
} from './AccountsSection';
import type { Account, AccountStatus, SecretsHealth } from './queries';

const DEFAULT_ID = '0190a0b0-0000-7000-8000-000000000001';
const MAX_ID = '0190a0b0-0000-7000-8000-000000000002';
const ACCOUNTS_DIR = '/data/accounts';
const FAKE_TOKEN = 'sk-ant-oat01-fake-token-for-tests';

function account(overrides: Partial<Account> = {}): Account {
  return {
    id: MAX_ID,
    slug: 'max',
    name: 'Max',
    configDir: `${ACCOUNTS_DIR}/max`,
    enabled: true,
    fallback: false,
    limitFiveHour: null,
    limitWeek: null,
    kind: 'claude',
    hasRunToken: false,
    createdAt: 1,
    updatedAt: 1,
    version: 1,
    ...overrides,
  };
}

function defaultAccount(): Account {
  return account({ id: DEFAULT_ID, slug: 'default', name: 'Default', configDir: null });
}

// A browser session confirmed for command changes.
const CONFIRMED: Record<string, Handler> = {
  'GET /api/v1/auth/me': () => json(200, { kind: 'session', elevatedUntil: Date.now() + 600_000 }),
};

// In-memory daemon for the accounts routes.
function accountsServer(
  initial: Account[] = [defaultAccount(), account()],
  // routes added to the daemon, and a refusal of token changes while it answers
  extra: Record<string, Handler> = {},
  refuseTokens: () => Response | null = () => null,
) {
  let items = [...initial];
  const find = (request: Request) => {
    const id = new URL(request.url).pathname.split('/')[4];
    return items.find((item) => item.id === id);
  };
  const change = (id: string, patch: Partial<Account>) => {
    items = items.map((item) =>
      item.id === id ? { ...item, ...patch, version: item.version + 1 } : item,
    );
    return items.find((item) => item.id === id);
  };
  const api = fakeApi({
    'GET /api/v1/accounts': () => json(200, { items, accountsDir: ACCOUNTS_DIR }),
    'POST /api/v1/accounts': async (request) => {
      const body = (await request.json()) as { name: string; configDir?: string };
      const created = account({
        id: `0190a0b0-0000-7000-8000-00000000001${String(items.length)}`,
        slug: body.name.toLowerCase(),
        name: body.name,
        configDir: body.configDir ?? `${ACCOUNTS_DIR}/${body.name.toLowerCase()}`,
      });
      items = [...items, created];
      return json(201, created);
    },
    [`PATCH /api/v1/accounts/${MAX_ID}`]: async (request) => {
      const { version, ...patch } = (await request.json()) as Partial<Account> & {
        version: number;
      };
      const current = find(request);
      if (!current) return problem(404, 'account-not-found', 'no such account');
      if (current.version !== version) return problem(409, 'version-conflict', 'stale');
      return json(200, change(current.id, patch));
    },
    [`PUT /api/v1/accounts/${MAX_ID}/run-token`]: async (request) => {
      const refused = refuseTokens();
      if (refused) return refused;
      const body = (await request.json()) as { token: string; version: number };
      const current = find(request);
      if (!current) return problem(404, 'account-not-found', 'no such account');
      if (!body.token.startsWith('sk-ant-oat')) {
        return problem(422, 'run-token-invalid', 'a run token starts with sk-ant-oat');
      }
      return json(200, change(current.id, { hasRunToken: true }));
    },
    [`POST /api/v1/accounts/${MAX_ID}/resume`]: (request) => {
      const current = find(request);
      if (!current) return problem(404, 'account-not-found', 'no such account');
      return json(200, change(current.id, { pausedUntil: null, pauseReason: null }));
    },
    [`DELETE /api/v1/accounts/${MAX_ID}/run-token`]: (request) => {
      const refused = refuseTokens();
      if (refused) return refused;
      const current = find(request);
      if (!current) return problem(404, 'account-not-found', 'no such account');
      return json(200, change(current.id, { hasRunToken: false }));
    },
    [`DELETE /api/v1/accounts/${MAX_ID}`]: (request) => {
      const version = Number(new URL(request.url).searchParams.get('version'));
      const current = find(request);
      if (!current) return problem(404, 'account-not-found', 'no such account');
      if (current.version !== version) return problem(409, 'version-conflict', 'stale');
      items = items.filter((item) => item.id !== current.id);
      return new Response(null, { status: 204 });
    },
    ...extra,
  });
  return {
    api,
    // Simulates a change made by another client.
    rename(name: string) {
      change(MAX_ID, { name });
    },
  };
}

function status(overrides: Partial<AccountStatus> = {}): AccountStatus {
  return {
    accountId: MAX_ID,
    slug: 'max',
    loggedIn: true,
    email: 'max@example.com',
    folder: `${ACCOUNTS_DIR}/max`,
    usage: {
      available: true,
      reason: null,
      plan: 'max',
      fiveHour: { percent: 42, resetsAt: 1_900_000_000_000 },
      sevenDay: { percent: 7, resetsAt: null },
      fetchedAt: 1,
    },
    ...overrides,
  };
}

function noNumbers(reason: keyof typeof REASONS, overrides: Partial<AccountStatus> = {}) {
  return status({
    usage: {
      available: false,
      reason,
      plan: null,
      fiveHour: null,
      sevenDay: null,
      fetchedAt: null,
    },
    ...overrides,
  });
}

async function row(name: string) {
  return within(await screen.findByRole('listitem', { name }));
}

// Opens a dialog with its button; it takes the button's name unless told.
async function dialogOf(button: string, title = button) {
  await userEvent.click(screen.getByRole('button', { name: button }));
  return within(screen.getByRole('dialog', { name: title }));
}

function newAccount() {
  return dialogOf('Add account', 'New account');
}

describe('AccountsSection', () => {
  it('lists the accounts with their switches, limits and folders', async () => {
    accountsServer([
      defaultAccount(),
      account({ fallback: true, limitFiveHour: 50, limitWeek: 80, hasRunToken: true }),
    ]);
    renderApp('/settings#accounts');
    const max = await row('Max');
    expect(max.getByText('max')).toBeInTheDocument();
    expect(max.getByText('fallback')).toBeInTheDocument();
    expect(max.getByText(`${ACCOUNTS_DIR}/max`)).toBeInTheDocument();
    expect(max.getByRole('checkbox', { name: 'Enabled' })).toBeChecked();
    expect(max.getByRole('checkbox', { name: 'Only as fallback' })).toBeChecked();
    expect(max.getByText('Limits: 5 hours 50%, week 80%')).toBeInTheDocument();
    expect(max.getByText('set')).toBeInTheDocument();
    const edit = await dialogOf('Edit Max');
    expect(edit.getByRole('textbox', { name: '5 hours limit in percent' })).toHaveValue('50');
    expect(edit.getByRole('textbox', { name: 'Week limit in percent' })).toHaveValue('80');
    await userEvent.keyboard('{Escape}');
    const server = await row('Default');
    expect(server.getByText('server login')).toBeInTheDocument();
    expect(server.getByText('No usage limits')).toBeInTheDocument();
    expect(server.queryByRole('button', { name: 'Remove Default' })).not.toBeInTheDocument();
    expect(server.getByRole('button', { name: 'Edit Default' })).toBeInTheDocument();
  });

  it('shows a paused account and resumes it before the pause ends', async () => {
    const { api } = accountsServer([
      defaultAccount(),
      account({ pausedUntil: 1_900_000_000_000, pauseReason: 'usage-limit' }),
    ]);
    renderApp('/settings#accounts');
    const max = await row('Max');
    expect(max.getByText(/^paused until /)).toBeInTheDocument();
    const server = await row('Default');
    expect(server.queryByRole('button', { name: 'Resume Default' })).not.toBeInTheDocument();
    await userEvent.click(max.getByRole('button', { name: 'Resume Max' }));
    await waitFor(() => {
      expect(api.requests(`POST /api/v1/accounts/${MAX_ID}/resume`)).toHaveLength(1);
    });
    await waitFor(() => {
      expect(max.queryByText(/^paused until /)).not.toBeInTheDocument();
    });
    expect(max.queryByRole('button', { name: 'Resume Max' })).not.toBeInTheDocument();
  });

  it('adds an account with its own folder or an existing one', async () => {
    const { api } = accountsServer([defaultAccount()]);
    renderApp('/settings#accounts');
    await row('Default');
    let form = await newAccount();
    await userEvent.type(form.getByRole('textbox', { name: 'Name' }), 'Work');
    await userEvent.click(form.getByRole('button', { name: 'Add account' }));
    expect(await row('Work')).toBeTruthy();
    const [first] = api.requests('POST /api/v1/accounts');
    expect(await first?.clone().json()).toEqual({ name: 'Work' });
    expect(screen.queryByRole('dialog', { name: 'New account' })).not.toBeInTheDocument();

    form = await newAccount();
    await userEvent.type(form.getByRole('textbox', { name: 'Name' }), 'Max');
    await userEvent.click(screen.getByText('Use an existing Claude folder'));
    await userEvent.type(form.getByRole('textbox', { name: 'Folder' }), ' ~/.mcacc/max ');
    await userEvent.click(form.getByRole('button', { name: 'Add account' }));
    await waitFor(() => {
      expect(api.requests('POST /api/v1/accounts')).toHaveLength(2);
    });
    const second = api.requests('POST /api/v1/accounts')[1];
    expect(await second?.clone().json()).toEqual({ name: 'Max', configDir: '~/.mcacc/max' });
  });

  it('takes over a typed folder on Enter instead of starting a login', async () => {
    const { api } = accountsServer([defaultAccount()]);
    renderApp('/settings#accounts');
    await row('Default');
    const form = await newAccount();
    await userEvent.type(form.getByRole('textbox', { name: 'Name' }), 'Max');
    await userEvent.click(form.getByText('Use an existing Claude folder'));
    await userEvent.type(form.getByRole('textbox', { name: 'Folder' }), '/x/claude{Enter}');
    await waitFor(() => {
      expect(api.requests('POST /api/v1/accounts')).toHaveLength(1);
    });
    const [request] = api.requests('POST /api/v1/accounts');
    expect(await request?.clone().json()).toEqual({ name: 'Max', configDir: '/x/claude' });
    expect(api.requests('POST /api/v1/accounts/login')).toHaveLength(0);
  });

  it('shows what the daemon says about a refused folder', async () => {
    const { api } = accountsServer([defaultAccount()]);
    api.set('POST /api/v1/accounts', () =>
      problem(422, 'account-invalid', 'the folder gone does not exist'),
    );
    renderApp('/settings#accounts');
    await row('Default');
    const form = await newAccount();
    await userEvent.type(form.getByRole('textbox', { name: 'Name' }), 'Odd');
    await userEvent.click(form.getByRole('button', { name: 'Add account' }));
    expect(await form.findByRole('alert')).toHaveTextContent('the folder gone does not exist');
  });

  it('switches an account off and on with its version', async () => {
    const { api } = accountsServer();
    renderApp('/settings#accounts');
    const max = await row('Max');
    await userEvent.click(max.getByRole('checkbox', { name: 'Enabled' }));
    await waitFor(() => {
      expect(max.getByRole('checkbox', { name: 'Enabled' })).not.toBeChecked();
    });
    expect(max.getByText('disabled')).toBeInTheDocument();
    expect(max.getByRole('checkbox', { name: 'Only as fallback' })).toBeDisabled();
    await userEvent.click(max.getByRole('checkbox', { name: 'Enabled' }));
    await waitFor(() => {
      expect(max.getByRole('checkbox', { name: 'Enabled' })).toBeChecked();
    });
    const bodies = await Promise.all(
      api.requests(`PATCH /api/v1/accounts/${MAX_ID}`).map((request) => request.clone().json()),
    );
    expect(bodies).toEqual([
      { enabled: false, version: 1 },
      { enabled: true, version: 2 },
    ]);
  });

  it('saves a limit and removes it when emptied', async () => {
    const { api } = accountsServer();
    renderApp('/settings#accounts');
    const max = await row('Max');
    let edit = await dialogOf('Edit Max');
    await userEvent.type(edit.getByRole('textbox', { name: 'Week limit in percent' }), '80');
    await userEvent.click(edit.getByRole('button', { name: 'Save' }));
    expect(await max.findByText('Limits: 5 hours -, week 80%')).toBeInTheDocument();
    expect(api.requests(`PATCH /api/v1/accounts/${MAX_ID}`)).toHaveLength(1);
    edit = await dialogOf('Edit Max');
    await userEvent.clear(edit.getByRole('textbox', { name: 'Week limit in percent' }));
    await userEvent.keyboard('{Enter}');
    await waitFor(() => {
      expect(api.requests(`PATCH /api/v1/accounts/${MAX_ID}`)).toHaveLength(2);
    });
    const bodies = await Promise.all(
      api.requests(`PATCH /api/v1/accounts/${MAX_ID}`).map((request) => request.clone().json()),
    );
    expect(bodies).toEqual([
      { limitWeek: 80, version: 1 },
      { limitWeek: null, version: 2 },
    ]);
  });

  it('refuses a limit outside 1 to 100 without asking the daemon', async () => {
    const { api } = accountsServer();
    renderApp('/settings#accounts');
    await row('Max');
    const edit = await dialogOf('Edit Max');
    const five = edit.getByRole('textbox', { name: '5 hours limit in percent' });
    for (const bad of ['0', '101', '5.5', 'many']) {
      await userEvent.clear(five);
      await userEvent.type(five, `${bad}{Enter}`);
      expect(edit.getByText(LIMIT_MESSAGE)).toBeInTheDocument();
      expect(five).toHaveAttribute('aria-invalid', 'true');
      expect(edit.getByRole('button', { name: 'Save' })).toBeDisabled();
    }
    expect(api.requests(`PATCH /api/v1/accounts/${MAX_ID}`)).toHaveLength(0);
  });

  it('sends the run token once, empties the field and never shows it again', async () => {
    const { api } = accountsServer(undefined, CONFIRMED);
    renderApp('/settings#accounts');
    const max = await row('Max');
    const form = await dialogOf('Set the run token of Max', 'Run token of Max');
    const input = form.getByLabelText('Run token');
    expect(input).toHaveAttribute('type', 'password');
    await userEvent.type(input, FAKE_TOKEN);
    await userEvent.click(form.getByRole('button', { name: 'Save token' }));

    expect(await max.findByText('set')).toBeInTheDocument();
    const [request] = api.requests(`PUT /api/v1/accounts/${MAX_ID}/run-token`);
    expect(await request?.clone().json()).toEqual({ token: FAKE_TOKEN, version: 1 });
    expect(max.queryByLabelText('Run token')).not.toBeInTheDocument();
    expect(document.body.textContent).not.toContain(FAKE_TOKEN);
    expect(screen.queryByDisplayValue(FAKE_TOKEN)).not.toBeInTheDocument();
  });

  it('explains a run token of the wrong shape and keeps no copy of it in the page', async () => {
    accountsServer(undefined, CONFIRMED);
    renderApp('/settings#accounts');
    await row('Max');
    const form = await dialogOf('Set the run token of Max', 'Run token of Max');
    await userEvent.type(form.getByLabelText('Run token'), 'sk-ant-api03-not-a-run-token');
    await userEvent.click(form.getByRole('button', { name: 'Save token' }));
    expect(await form.findByRole('alert')).toHaveTextContent(
      'This does not look like a token of `claude setup-token`',
    );
    expect(document.body.textContent).not.toContain('sk-ant-api03-not-a-run-token');
  });

  it('keeps Save off until the session is confirmed, then saves the run token', async () => {
    let elevatedUntil: number | null = null;
    const { api } = accountsServer(undefined, {
      'GET /api/v1/auth/me': () => json(200, { kind: 'session', elevatedUntil }),
      'POST /api/v1/auth/step-up': () => {
        elevatedUntil = Date.now() + 600_000;
        return json(200, { elevatedUntil });
      },
    });
    renderApp('/settings#accounts');
    const max = await row('Max');
    const form = await dialogOf('Set the run token of Max', 'Run token of Max');
    expect(await form.findByLabelText('Confirmation code')).toBeInTheDocument();
    await userEvent.type(form.getByLabelText('Run token'), FAKE_TOKEN);
    expect(form.getByRole('button', { name: 'Save token' })).toBeDisabled();
    await userEvent.type(form.getByLabelText('Run token'), '{Enter}');
    expect(api.requests(`PUT /api/v1/accounts/${MAX_ID}/run-token`)).toHaveLength(0);
    await userEvent.type(form.getByLabelText('Confirmation code'), 'ABC123');
    await userEvent.click(form.getByRole('button', { name: 'Confirm' }));
    await waitFor(() => {
      expect(form.queryByLabelText('Confirmation code')).not.toBeInTheDocument();
    });
    await waitFor(() => {
      expect(form.getByRole('button', { name: 'Save token' })).toBeEnabled();
    });
    await userEvent.click(form.getByRole('button', { name: 'Save token' }));
    expect(await max.findByText('set')).toBeInTheDocument();
    expect(api.requests(`PUT /api/v1/accounts/${MAX_ID}/run-token`)).toHaveLength(1);
    expect(document.body.textContent).not.toContain(FAKE_TOKEN);
  });

  it('asks for a confirmation when the daemon refuses a saved run token', async () => {
    const { api } = accountsServer(undefined, CONFIRMED, () =>
      problem(403, 'step-up-required', 'needs a confirmation first'),
    );
    renderApp('/settings#accounts');
    await row('Max');
    const form = await dialogOf('Set the run token of Max', 'Run token of Max');
    await userEvent.type(form.getByLabelText('Run token'), FAKE_TOKEN);
    await userEvent.click(form.getByRole('button', { name: 'Save token' }));
    await waitFor(() => {
      expect(api.requests(`PUT /api/v1/accounts/${MAX_ID}/run-token`)).toHaveLength(1);
    });
    expect(await form.findByText('Confirmed - save the token now.')).toBeInTheDocument();
    expect(form.queryByRole('alert')).not.toBeInTheDocument();
  });

  it('shows no confirmation panel to a confirmed session', async () => {
    accountsServer(undefined, {
      'GET /api/v1/auth/me': () =>
        json(200, { kind: 'session', elevatedUntil: Date.now() + 600_000 }),
    });
    renderApp('/settings#accounts');
    await row('Max');
    const form = await dialogOf('Set the run token of Max', 'Run token of Max');
    expect(form.queryByLabelText('Confirmation code')).not.toBeInTheDocument();
  });

  it('tells where to confirm when removing a run token is refused', async () => {
    accountsServer([defaultAccount(), account({ hasRunToken: true })], {}, () =>
      problem(403, 'step-up-required', 'needs a confirmation first'),
    );
    renderApp('/settings#accounts');
    const max = await row('Max');
    await userEvent.click(max.getByRole('button', { name: 'Remove the run token of Max' }));
    expect(await max.findByRole('alert')).toHaveTextContent(
      /needs a confirmation.*nullradix confirm/,
    );
    expect(max.getByText('set')).toBeInTheDocument();
  });

  it('removes a run token', async () => {
    const { api } = accountsServer([defaultAccount(), account({ hasRunToken: true })]);
    renderApp('/settings#accounts');
    const max = await row('Max');
    await userEvent.click(max.getByRole('button', { name: 'Remove the run token of Max' }));
    expect(
      await max.findByRole('button', { name: 'Set the run token of Max' }),
    ).toBeInTheDocument();
    const [request] = api.requests(`DELETE /api/v1/accounts/${MAX_ID}/run-token`);
    expect(new URL(request?.url ?? '').search).toBe('?version=1');
  });

  it('renames an account and reports a conflict with a refetch', async () => {
    const server = accountsServer();
    renderApp('/settings#accounts');
    await row('Max');
    const form = await dialogOf('Edit Max');
    server.rename('Max elsewhere');
    const input = form.getByRole('textbox', { name: 'Name' });
    await userEvent.clear(input);
    await userEvent.type(input, 'Mine');
    await userEvent.click(form.getByRole('button', { name: 'Save' }));
    expect(await form.findByRole('alert')).toHaveTextContent(CONFLICT_MESSAGE);
    expect(await screen.findByText('Max elsewhere')).toBeInTheDocument();
  });

  it('refuses to save over a change the list loaded while the dialog was open', async () => {
    const server = accountsServer();
    renderApp('/settings#accounts');
    const max = await row('Max');
    const form = await dialogOf('Edit Max');
    await userEvent.type(form.getByRole('textbox', { name: 'Week limit in percent' }), '50');
    await waitFor(() => {
      expect(FakeEventSource.instances).not.toHaveLength(0);
    });
    server.rename('Max elsewhere');
    act(() => {
      FakeEventSource.latest().emit(
        'change',
        { seq: 3, entity: 'account', entityId: MAX_ID, op: 'update', at: 2 },
        '3',
      );
    });
    expect(await screen.findByRole('listitem', { name: 'Max elsewhere' })).toBeInTheDocument();
    await userEvent.click(form.getByRole('button', { name: 'Save' }));
    expect(await form.findByRole('alert')).toHaveTextContent(CONFLICT_MESSAGE);
    const [first] = server.api.requests(`PATCH /api/v1/accounts/${MAX_ID}`);
    expect(await first?.clone().json()).toEqual({ limitWeek: 50, version: 1 });
    expect(max).toBeTruthy();
  });

  it('removes an account after confirmation and offers the folder only below the accounts folder', async () => {
    const { api } = accountsServer(undefined, CONFIRMED);
    renderApp('/settings#accounts');
    const max = await row('Max');
    await userEvent.click(max.getByRole('button', { name: 'Remove Max' }));
    const confirm = within(screen.getByRole('alertdialog', { name: 'Remove Max' }));
    await userEvent.click(confirm.getByRole('button', { name: 'Cancel' }));
    expect(api.requests(`DELETE /api/v1/accounts/${MAX_ID}`)).toHaveLength(0);

    await userEvent.click(max.getByRole('button', { name: 'Remove Max' }));
    const again = within(screen.getByRole('alertdialog', { name: 'Remove Max' }));
    await userEvent.click(again.getByRole('checkbox'));
    await userEvent.click(again.getByRole('button', { name: 'Remove' }));
    await waitFor(() => {
      expect(screen.queryByRole('listitem', { name: 'Max' })).not.toBeInTheDocument();
    });
    const [request] = api.requests(`DELETE /api/v1/accounts/${MAX_ID}`);
    expect(new URL(request?.url ?? '').search).toBe('?version=1&deleteDir=true');
  });

  it('keeps Remove off and shows the confirmation panel until the session is confirmed', async () => {
    let elevatedUntil: number | null = null;
    const { api } = accountsServer(undefined, {
      'GET /api/v1/auth/me': () => json(200, { kind: 'session', elevatedUntil }),
      'POST /api/v1/auth/step-up': () => {
        elevatedUntil = Date.now() + 600_000;
        return json(200, { elevatedUntil });
      },
    });
    renderApp('/settings#accounts');
    const max = await row('Max');
    await userEvent.click(max.getByRole('button', { name: 'Remove Max' }));
    const confirm = within(screen.getByRole('alertdialog', { name: 'Remove Max' }));
    expect(await confirm.findByLabelText('Confirmation code')).toBeInTheDocument();
    expect(confirm.getByRole('button', { name: 'Remove' })).toBeDisabled();
    expect(api.requests(`DELETE /api/v1/accounts/${MAX_ID}`)).toHaveLength(0);
    await userEvent.type(confirm.getByLabelText('Confirmation code'), 'ABC123');
    await userEvent.click(confirm.getByRole('button', { name: 'Confirm' }));
    await waitFor(() => {
      expect(confirm.getByRole('button', { name: 'Remove' })).toBeEnabled();
    });
    await userEvent.click(confirm.getByRole('button', { name: 'Remove' }));
    await waitFor(() => {
      expect(screen.queryByRole('listitem', { name: 'Max' })).not.toBeInTheDocument();
    });
    expect(api.requests(`DELETE /api/v1/accounts/${MAX_ID}`)).toHaveLength(1);
  });

  it('says only the person removes an account when the daemon refuses the removal', async () => {
    const { api } = accountsServer(undefined, {
      ...CONFIRMED,
      [`DELETE /api/v1/accounts/${MAX_ID}`]: () =>
        problem(403, 'command-change-needs-person', 'only the person can'),
    });
    renderApp('/settings#accounts');
    const max = await row('Max');
    await userEvent.click(max.getByRole('button', { name: 'Remove Max' }));
    const confirm = within(screen.getByRole('alertdialog', { name: 'Remove Max' }));
    await userEvent.click(confirm.getByRole('button', { name: 'Remove' }));
    expect(await confirm.findByRole('alert')).toHaveTextContent(
      'Only the person in the app can remove an account.',
    );
    expect(api.requests(`DELETE /api/v1/accounts/${MAX_ID}`)).toHaveLength(1);
    expect(screen.getByRole('listitem', { name: 'Max' })).toBeInTheDocument();
  });

  it('does not offer to delete a folder the account does not own', async () => {
    accountsServer([defaultAccount(), account({ configDir: '/profiles/work' })], CONFIRMED);
    renderApp('/settings#accounts');
    const max = await row('Max');
    await userEvent.click(max.getByRole('button', { name: 'Remove Max' }));
    const confirm = within(screen.getByRole('alertdialog', { name: 'Remove Max' }));
    expect(confirm.queryByRole('checkbox')).not.toBeInTheDocument();
  });

  it('refetches the list when the change stream reports an account change', async () => {
    const server = accountsServer();
    renderApp('/settings#accounts');
    await row('Max');
    await waitFor(() => {
      expect(FakeEventSource.instances).not.toHaveLength(0);
    });
    server.rename('Max live');
    act(() => {
      FakeEventSource.latest().emit(
        'change',
        { seq: 3, entity: 'account', entityId: MAX_ID, op: 'update', at: 2 },
        '3',
      );
    });
    expect(await screen.findByRole('listitem', { name: 'Max live' })).toBeInTheDocument();
  });
});

describe('AccountsSection usage', () => {
  it('shows email, plan and both limit windows with their reset time', async () => {
    const { api } = accountsServer();
    api.set('GET /api/v1/accounts/usage', () => json(200, { enabled: true, items: [status()] }));
    renderApp('/settings#accounts');
    const max = await row('Max');
    const usage = within(await max.findByLabelText('Usage of Max'));
    expect(usage.getByText('max@example.com')).toBeInTheDocument();
    expect(usage.getByText('max')).toBeInTheDocument();
    expect(usage.getByText('42%')).toBeInTheDocument();
    expect(usage.getByText('7%')).toBeInTheDocument();
    expect(usage.getByRole('meter', { name: '5 hours usage' })).toHaveValue(42);
    expect(usage.getByText(/resets \d/)).toBeInTheDocument();
    expect(usage.queryByText(REASONS['no-login'])).not.toBeInTheDocument();
  });

  it('says why there are no numbers', async () => {
    const { api } = accountsServer();
    api.set('GET /api/v1/accounts/usage', () =>
      json(200, {
        enabled: true,
        items: [
          noNumbers('no-login', {
            accountId: DEFAULT_ID,
            slug: 'default',
            loggedIn: false,
            email: null,
          }),
          noNumbers('token-expired'),
        ],
      }),
    );
    renderApp('/settings#accounts');
    const max = await row('Max');
    expect(await max.findByText(REASONS['token-expired'])).toBeInTheDocument();
    const server = await row('Default');
    expect(await server.findByText(REASONS['no-login'])).toBeInTheDocument();
    expect(server.getByText('not logged in')).toBeInTheDocument();
  });

  it('shows no missing login while the usage is switched off', async () => {
    const { api } = accountsServer();
    api.set('GET /api/v1/accounts/usage', () =>
      json(200, {
        enabled: false,
        items: [noNumbers('off', { loggedIn: null, email: null })],
      }),
    );
    renderApp('/settings#accounts');
    const max = await row('Max');
    expect(await max.findByText(REASONS.off)).toBeInTheDocument();
    expect(max.getByText('login not checked while Claude usage is off')).toBeInTheDocument();
    expect(max.queryByText('not logged in')).not.toBeInTheDocument();
    const login = max.getByRole('button', { name: 'Log in Max with Claude' });
    expect(login).not.toHaveClass('primary');
  });

  it('marks a window that reached the limit of the account', async () => {
    const { api } = accountsServer([defaultAccount(), account({ limitFiveHour: 40 })]);
    api.set('GET /api/v1/accounts/usage', () => json(200, { enabled: true, items: [status()] }));
    renderApp('/settings#accounts');
    const max = await row('Max');
    const usage = within(await max.findByLabelText('Usage of Max'));
    expect(usage.getByText('42%').closest('.account-meter')).toHaveClass('over');
    expect(usage.getByText('7%').closest('.account-meter')).not.toHaveClass('over');
  });

  it('shows no usage line while the usage is not known yet', async () => {
    accountsServer();
    renderApp('/settings#accounts');
    const max = await row('Max');
    expect(max.queryByLabelText('Usage of Max')).not.toBeInTheDocument();
  });
});

// In-memory login of the account Max; the usage route carries its state.
function loginServer(initial: AccountStatus['login'] = null) {
  let login = initial;
  const server = accountsServer();
  server.api.set('GET /api/v1/accounts/usage', () =>
    json(200, { enabled: true, items: [status({ login, loggedIn: login?.state === 'done' })] }),
  );
  server.api.set(`POST /api/v1/accounts/${MAX_ID}/login`, () => {
    login = { state: 'running', startedAt: 1, url: null, output: '' };
    return json(202, login);
  });
  server.api.set(`POST /api/v1/accounts/${MAX_ID}/login/code`, () => {
    login = { state: 'done', startedAt: 1, url: null, output: '' };
    return new Response(null, { status: 204 });
  });
  server.api.set(`DELETE /api/v1/accounts/${MAX_ID}/login`, () => {
    login = { state: 'cancelled', startedAt: 1, url: null, output: '' };
    return new Response(null, { status: 204 });
  });
  return server;
}

describe('AccountsSection login', () => {
  it('starts a login, takes the code of the browser and finishes', async () => {
    const { api } = loginServer();
    renderApp('/settings#accounts');
    const max = await row('Max');
    await userEvent.click(await max.findByRole('button', { name: 'Log in Max with Claude' }));
    const box = within(await max.findByRole('group', { name: 'Login of Max' }));
    expect(box.getByText(/Claude then shows a code/)).toBeInTheDocument();
    const [start] = api.requests(`POST /api/v1/accounts/${MAX_ID}/login`);
    expect(await start?.clone().json()).toEqual({});

    const input = box.getByRole('textbox', { name: 'Code from the browser' });
    expect(box.getByRole('button', { name: 'Send code' })).toBeDisabled();
    await userEvent.type(input, ' fake-code ');
    await userEvent.click(box.getByRole('button', { name: 'Send code' }));
    await waitFor(() => {
      expect(max.queryByRole('group', { name: 'Login of Max' })).not.toBeInTheDocument();
    });
    const [code] = api.requests(`POST /api/v1/accounts/${MAX_ID}/login/code`);
    expect(await code?.clone().json()).toEqual({ code: 'fake-code' });
    expect(document.body.textContent).not.toContain('fake-code');
    expect(await max.findByRole('button', { name: 'Log in Max with Claude' })).toHaveTextContent(
      'Log in again',
    );
  });

  it('links the login page and cancels a running login', async () => {
    const { api } = loginServer({
      state: 'running',
      startedAt: 1,
      url: 'https://claude.ai/oauth/authorize?x=1',
      output: '',
    });
    renderApp('/settings#accounts');
    const max = await row('Max');
    const box = within(await max.findByRole('group', { name: 'Login of Max' }));
    expect(box.getByRole('link', { name: 'Open the login page' })).toHaveAttribute(
      'href',
      'https://claude.ai/oauth/authorize?x=1',
    );
    await userEvent.click(box.getByRole('button', { name: 'Cancel login' }));
    await waitFor(() => {
      expect(api.requests(`DELETE /api/v1/accounts/${MAX_ID}/login`)).toHaveLength(1);
    });
    await waitFor(() => {
      expect(max.queryByRole('group', { name: 'Login of Max' })).not.toBeInTheDocument();
    });
  });

  it('shows why a login failed and offers to try again', async () => {
    const { api } = loginServer({
      state: 'failed',
      startedAt: 1,
      url: 'https://claude.ai/login',
      output:
        'Opening browser to sign in...\nvisit https://claude.ai/login\nPaste code here if prompted > \nerror: the code was not accepted\n',
    });
    renderApp('/settings#accounts');
    const max = await row('Max');
    const box = within(await max.findByRole('group', { name: 'Login of Max' }));
    expect(box.getByText('The login failed.')).toBeInTheDocument();
    expect(box.getByText('error: the code was not accepted')).toBeInTheDocument();
    expect(box.queryByText(/Opening browser/)).not.toBeInTheDocument();
    await userEvent.click(box.getByRole('button', { name: 'Try again' }));
    await waitFor(() => {
      expect(api.requests(`POST /api/v1/accounts/${MAX_ID}/login`)).toHaveLength(1);
    });
    expect(await max.findByRole('group', { name: 'Login of Max' })).toBeInTheDocument();
  });

  it('shows what the daemon says when the login cannot start', async () => {
    const { api } = loginServer();
    api.set(`POST /api/v1/accounts/${MAX_ID}/login`, () =>
      problem(422, 'account-invalid', 'not an email address'),
    );
    renderApp('/settings#accounts');
    const max = await row('Max');
    await userEvent.click(await max.findByRole('button', { name: 'Log in Max with Claude' }));
    expect(await max.findByRole('alert')).toHaveTextContent('not an email address');
  });

  it('offers the Claude command when a login cannot find Claude Code', async () => {
    const { api } = loginServer();
    api.set(`POST /api/v1/accounts/${MAX_ID}/login`, () =>
      problem(503, 'claude-not-found', 'Claude Code was not found as claude'),
    );
    renderApp('/settings#accounts');
    const max = await row('Max');
    await userEvent.click(await max.findByRole('button', { name: 'Log in Max with Claude' }));
    expect(await max.findByRole('alert')).toHaveTextContent(
      'Claude Code was not found. Install it, then try again.',
    );
    expect(max.getByRole('link', { name: 'Set the Claude command' })).toHaveAttribute(
      'href',
      '/settings#dispatcher/claude',
    );
  });

  it('offers the Claude command when an add with a login cannot find Claude Code', async () => {
    const { api } = accountsServer([defaultAccount()]);
    api.set('POST /api/v1/accounts/login', () =>
      problem(503, 'claude-not-found', 'Claude Code was not found as claude'),
    );
    renderApp('/settings#accounts');
    await row('Default');
    const form = await newAccount();
    await userEvent.type(form.getByRole('textbox', { name: 'Email' }), 'me@example.com');
    await userEvent.click(form.getByRole('button', { name: 'Add and log in with Claude' }));
    expect(await form.findByRole('alert')).toHaveTextContent(
      'Claude Code was not found. Install it, then try again.',
    );
    expect(form.getByRole('link', { name: 'Set the Claude command' })).toHaveAttribute(
      'href',
      '/settings#dispatcher/claude',
    );
  });

  it('adds an account and logs it in with only an email', async () => {
    const { api } = accountsServer([defaultAccount()]);
    api.set('POST /api/v1/accounts/login', () =>
      json(202, {
        account: account({ name: 'me@example.com', slug: 'me-example-com' }),
        login: { state: 'running', startedAt: 1, url: null, output: '' },
      }),
    );
    renderApp('/settings#accounts');
    await row('Default');
    const form = await newAccount();
    await userEvent.type(form.getByRole('textbox', { name: 'Email' }), ' me@example.com ');
    await userEvent.click(form.getByRole('button', { name: 'Add and log in with Claude' }));
    await waitFor(() => {
      expect(api.requests('POST /api/v1/accounts/login')).toHaveLength(1);
    });
    const [request] = api.requests('POST /api/v1/accounts/login');
    expect(await request?.clone().json()).toEqual({ email: 'me@example.com' });
    expect(screen.queryByRole('dialog', { name: 'New account' })).not.toBeInTheDocument();
  });

  it('keeps a plain add independent of the email', async () => {
    const { api } = accountsServer([defaultAccount()]);
    renderApp('/settings#accounts');
    await row('Default');
    const form = await newAccount();
    expect(form.getByRole('button', { name: 'Add account' })).toBeDisabled();
    await userEvent.type(form.getByRole('textbox', { name: 'Name' }), 'Work');
    await userEvent.click(form.getByRole('button', { name: 'Add account' }));
    await waitFor(() => {
      expect(api.requests('POST /api/v1/accounts')).toHaveLength(1);
    });
  });

  describe('locked secrets', () => {
    const LOCKED: SecretsHealth = {
      status: 'locked',
      cause: 'key-missing',
      backend: 'Credential Manager',
    };
    const READY: SecretsHealth = { status: 'ready', cause: null, backend: 'Credential Manager' };

    // A daemon whose secrets stay locked until a reset went through.
    function lockedServer(
      secrets: SecretsHealth,
      extra:
        | Record<string, Handler>
        | ((lock: (next: SecretsHealth) => void) => Record<string, Handler>) = {},
    ) {
      let current = secrets;
      const lock = (next: SecretsHealth) => {
        current = next;
      };
      return accountsServer(undefined, {
        ...CONFIRMED,
        'GET /api/v1/secrets/status': () => json(200, current),
        'POST /api/v1/secrets/reset': () => {
          current = READY;
          return json(200, { accounts: 1 });
        },
        ...(typeof extra === 'function' ? extra(lock) : extra),
      });
    }

    async function resetDialog() {
      await userEvent.click(await screen.findByRole('button', { name: 'Reset secrets' }));
      return within(screen.getByRole('alertdialog', { name: 'Reset secrets' }));
    }

    it('names the cause and the remedy while the data key is missing', async () => {
      lockedServer(LOCKED);
      renderApp('/settings#accounts');
      expect(await screen.findByText('The stored tokens are locked.')).toBeInTheDocument();
      const text = screen.getByText(new RegExp(LOCKED_CAUSE['key-missing']));
      expect(text).toHaveTextContent(LOCKED_REMEDY);
      expect(text).toHaveTextContent('Credential Manager');
      expect(screen.getByRole('button', { name: 'Reset secrets' })).toBeInTheDocument();
    });

    it('says a database that does not answer needs no reset', async () => {
      lockedServer({ ...LOCKED, cause: 'database-failed' });
      renderApp('/settings#accounts');
      expect(await screen.findByText(DATABASE_FAILED)).toBeInTheDocument();
      expect(screen.queryByRole('button', { name: 'Reset secrets' })).not.toBeInTheDocument();
    });

    it('asks the daemon to look, not the health check', async () => {
      const { api } = lockedServer(LOCKED);
      renderApp('/settings#accounts');
      expect(await screen.findByText('The stored tokens are locked.')).toBeInTheDocument();
      expect(api.requests('GET /api/v1/secrets/status').length).toBeGreaterThan(0);
    });

    it('tells a token that lost to a reset to be entered again', async () => {
      lockedServer(READY, {
        [`PUT /api/v1/accounts/${MAX_ID}/run-token`]: () =>
          problem(409, 'secret-vault-changed', 'reset meanwhile'),
      });
      renderApp('/settings#accounts');
      await row('Max');
      const form = await dialogOf('Set the run token of Max', 'Run token of Max');
      await userEvent.type(form.getByLabelText('Run token'), FAKE_TOKEN);
      await userEvent.click(form.getByRole('button', { name: 'Save token' }));
      expect(await form.findByRole('alert')).toHaveTextContent('reset in the meantime');
    });

    it('asks for the status again after a token write lost the key and offers the reset', async () => {
      const { api } = lockedServer(READY, (lock) => ({
        [`PUT /api/v1/accounts/${MAX_ID}/run-token`]: () => {
          lock(LOCKED);
          return problem(503, 'secret-key-missing', 'the data key is missing');
        },
      }));
      renderApp('/settings#accounts');
      await row('Max');
      expect(screen.queryByRole('button', { name: 'Reset secrets' })).not.toBeInTheDocument();
      const asked = api.requests('GET /api/v1/secrets/status').length;
      const form = await dialogOf('Set the run token of Max', 'Run token of Max');
      await userEvent.type(form.getByLabelText('Run token'), FAKE_TOKEN);
      await userEvent.click(form.getByRole('button', { name: 'Save token' }));
      expect(await screen.findByRole('button', { name: 'Reset secrets' })).toBeInTheDocument();
      expect(api.requests('GET /api/v1/secrets/status').length).toBeGreaterThan(asked);
      expect(document.body.textContent).not.toContain(FAKE_TOKEN);
    });

    it('names the other causes with the same remedy', async () => {
      lockedServer({ ...LOCKED, cause: 'key-wrong' });
      renderApp('/settings#accounts');
      expect(await screen.findByText(new RegExp(LOCKED_CAUSE['key-wrong']))).toBeInTheDocument();
      expect(screen.getByText(new RegExp(LOCKED_REMEDY))).toBeInTheDocument();
    });

    it('shows nothing while the secrets are ready', async () => {
      lockedServer(READY);
      renderApp('/settings#accounts');
      await row('Max');
      expect(screen.queryByText('The stored tokens are locked.')).not.toBeInTheDocument();
      expect(screen.queryByRole('button', { name: 'Reset secrets' })).not.toBeInTheDocument();
    });

    it('offers no reset when only the secret store does not answer', async () => {
      lockedServer({ ...LOCKED, cause: 'store-unreachable' });
      renderApp('/settings#accounts');
      expect(await screen.findByText(new RegExp(STORE_UNREACHABLE))).toBeInTheDocument();
      expect(screen.queryByRole('button', { name: 'Reset secrets' })).not.toBeInTheDocument();
    });

    it('says every stored token is deleted, resets after the confirmation and unlocks', async () => {
      const { api } = lockedServer(LOCKED);
      renderApp('/settings#accounts');
      await row('Max');
      const dialog = await resetDialog();
      expect(
        dialog.getByText(/Every stored token of every account is deleted/),
      ).toBeInTheDocument();
      expect(api.requests('POST /api/v1/secrets/reset')).toHaveLength(0);
      await userEvent.click(dialog.getByRole('button', { name: 'Reset secrets' }));
      await waitFor(() => {
        expect(screen.queryByRole('alertdialog')).not.toBeInTheDocument();
      });
      expect(api.requests('POST /api/v1/secrets/reset')).toHaveLength(1);
      await waitFor(() => {
        expect(screen.queryByText('The stored tokens are locked.')).not.toBeInTheDocument();
      });
    });

    it('keeps Reset off and shows the confirmation panel until the session is confirmed', async () => {
      let elevatedUntil: number | null = null;
      const { api } = lockedServer(LOCKED, {
        'GET /api/v1/auth/me': () => json(200, { kind: 'session', elevatedUntil }),
        'POST /api/v1/auth/step-up': () => {
          elevatedUntil = Date.now() + 600_000;
          return json(200, { elevatedUntil });
        },
      });
      renderApp('/settings#accounts');
      const dialog = await resetDialog();
      expect(await dialog.findByLabelText('Confirmation code')).toBeInTheDocument();
      expect(dialog.getByRole('button', { name: 'Reset secrets' })).toBeDisabled();
      expect(api.requests('POST /api/v1/secrets/reset')).toHaveLength(0);
      await userEvent.type(dialog.getByLabelText('Confirmation code'), 'ABC123');
      await userEvent.click(dialog.getByRole('button', { name: 'Confirm' }));
      await waitFor(() => {
        expect(dialog.getByRole('button', { name: 'Reset secrets' })).toBeEnabled();
      });
      await userEvent.click(dialog.getByRole('button', { name: 'Reset secrets' }));
      await waitFor(() => {
        expect(api.requests('POST /api/v1/secrets/reset')).toHaveLength(1);
      });
    });

    it('asks for a confirmation when the daemon refuses the reset', async () => {
      const { api } = lockedServer(LOCKED, {
        'POST /api/v1/secrets/reset': () =>
          problem(403, 'step-up-required', 'needs a confirmation first'),
      });
      renderApp('/settings#accounts');
      const dialog = await resetDialog();
      await userEvent.click(dialog.getByRole('button', { name: 'Reset secrets' }));
      await waitFor(() => {
        expect(api.requests('POST /api/v1/secrets/reset')).toHaveLength(1);
      });
      expect(await dialog.findByText('Confirmed - reset the secrets now.')).toBeInTheDocument();
      expect(dialog.queryByRole('alert')).not.toBeInTheDocument();
    });

    it('says only the person resets the secrets when the daemon refuses', async () => {
      lockedServer(LOCKED, {
        'POST /api/v1/secrets/reset': () =>
          problem(403, 'command-change-needs-person', 'only the person can'),
      });
      renderApp('/settings#accounts');
      const dialog = await resetDialog();
      await userEvent.click(dialog.getByRole('button', { name: 'Reset secrets' }));
      expect(await dialog.findByRole('alert')).toHaveTextContent(
        'Only the person in the app can reset the secrets.',
      );
    });
  });
});

const CODEX_ID = '0190a0b0-0000-7000-8000-000000000003';

function codexAccount(overrides: Partial<Account> = {}): Account {
  return account({
    id: CODEX_ID,
    slug: 'gpt',
    name: 'GPT',
    kind: 'codex',
    configDir: `${ACCOUNTS_DIR}/gpt`,
    ...overrides,
  });
}

function codexStatus(overrides: Partial<AccountStatus> = {}): AccountStatus {
  return status({
    accountId: CODEX_ID,
    slug: 'gpt',
    email: 'gpt@example.com',
    ...overrides,
  });
}

const CODEX_LOGIN = `/api/v1/accounts/${CODEX_ID}/login`;

describe('AccountsSection codex', () => {
  it('sends the kind when it adds a Codex account', async () => {
    const { api } = accountsServer([defaultAccount()]);
    renderApp('/settings#accounts');
    await row('Default');
    const form = await newAccount();
    await choose(form.getByRole('combobox', { name: 'Account type' }), 'ChatGPT (Codex)');
    expect(form.queryByRole('textbox', { name: 'Email' })).not.toBeInTheDocument();
    expect(form.getByRole('button', { name: 'Add and log in with ChatGPT' })).toBeInTheDocument();
    await userEvent.type(form.getByRole('textbox', { name: 'Name' }), 'Work');
    await userEvent.click(form.getByRole('button', { name: 'Add account' }));
    await waitFor(() => {
      expect(api.requests('POST /api/v1/accounts')).toHaveLength(1);
    });
    const [request] = api.requests('POST /api/v1/accounts');
    expect(await request?.clone().json()).toEqual({ name: 'Work', kind: 'codex' });
  });

  it('adds a Codex account and logs it in, with a device code on request', async () => {
    const { api } = accountsServer([defaultAccount()]);
    api.set('POST /api/v1/accounts/login', () =>
      json(202, {
        account: codexAccount(),
        login: { state: 'running', startedAt: 1, url: null, output: '' },
      }),
    );
    renderApp('/settings#accounts');
    await row('Default');
    const form = await newAccount();
    await choose(form.getByRole('combobox', { name: 'Account type' }), 'ChatGPT (Codex)');
    await userEvent.click(form.getByRole('checkbox', { name: 'Log in with a device code' }));
    await userEvent.type(form.getByRole('textbox', { name: 'Name' }), 'GPT');
    await userEvent.click(form.getByRole('button', { name: 'Add and log in with ChatGPT' }));
    await waitFor(() => {
      expect(api.requests('POST /api/v1/accounts/login')).toHaveLength(1);
    });
    const [request] = api.requests('POST /api/v1/accounts/login');
    expect(await request?.clone().json()).toEqual({ kind: 'codex', name: 'GPT', device: true });
    expect(screen.queryByRole('dialog', { name: 'New account' })).not.toBeInTheDocument();
  });

  it('shows the device code and the login page, and asks for no code', async () => {
    const { api } = accountsServer([defaultAccount(), codexAccount()]);
    api.set('GET /api/v1/accounts/usage', () =>
      json(200, {
        enabled: true,
        items: [
          codexStatus({
            loggedIn: false,
            login: {
              state: 'running',
              startedAt: 1,
              url: 'https://auth.openai.com/codex/device',
              deviceCode: 'ABCD-1234',
              output: '',
            },
          }),
        ],
      }),
    );
    renderApp('/settings#accounts');
    const gpt = await row('GPT');
    const box = within(await gpt.findByRole('group', { name: 'Login of GPT' }));
    expect(box.getByText('ABCD-1234')).toBeInTheDocument();
    expect(box.getByRole('link', { name: 'Open the login page' })).toHaveAttribute(
      'href',
      'https://auth.openai.com/codex/device',
    );
    expect(box.queryByRole('textbox')).not.toBeInTheDocument();
    expect(box.queryByRole('button', { name: 'Send code' })).not.toBeInTheDocument();
    expect(box.getByRole('button', { name: 'Cancel login' })).toBeInTheDocument();
  });

  it('shows the login page of a browser login without a code', async () => {
    const { api } = accountsServer([defaultAccount(), codexAccount()]);
    api.set('GET /api/v1/accounts/usage', () =>
      json(200, {
        enabled: true,
        items: [
          codexStatus({
            loggedIn: false,
            login: {
              state: 'running',
              startedAt: 1,
              url: 'https://auth.openai.com/oauth/authorize?x=1',
              output: '',
            },
          }),
        ],
      }),
    );
    renderApp('/settings#accounts');
    const box = within(await (await row('GPT')).findByRole('group', { name: 'Login of GPT' }));
    expect(box.getByText(/The login ends by itself/)).toBeInTheDocument();
    expect(box.getByRole('link', { name: 'Open the login page' })).toBeInTheDocument();
    expect(box.queryByRole('textbox')).not.toBeInTheDocument();
  });

  it('starts a Codex login with a device code only when asked', async () => {
    const { api } = accountsServer([defaultAccount(), codexAccount()]);
    api.set(`POST ${CODEX_LOGIN}`, () =>
      json(202, { state: 'running', startedAt: 1, url: null, output: '' }),
    );
    renderApp('/settings#accounts');
    const gpt = await row('GPT');
    await userEvent.click(await gpt.findByRole('button', { name: 'Log in GPT with ChatGPT' }));
    await waitFor(() => {
      expect(api.requests(`POST ${CODEX_LOGIN}`)).toHaveLength(1);
    });
    await userEvent.click(gpt.getByRole('checkbox', { name: 'Log in GPT with a device code' }));
    await userEvent.click(gpt.getByRole('button', { name: 'Log in GPT with ChatGPT' }));
    await waitFor(() => {
      expect(api.requests(`POST ${CODEX_LOGIN}`)).toHaveLength(2);
    });
    const bodies = await Promise.all(
      api.requests(`POST ${CODEX_LOGIN}`).map((request) => request.clone().json()),
    );
    expect(bodies).toEqual([{}, { device: true }]);
  });

  it('offers no login for an OpenRouter account', async () => {
    accountsServer([
      defaultAccount(),
      codexAccount({ slug: 'router', name: 'Router', kind: 'openrouter' }),
    ]);
    renderApp('/settings#accounts');
    const router = await row('Router');
    expect(router.queryByRole('button', { name: /^Log in Router/ })).not.toBeInTheDocument();
    expect(router.queryByRole('checkbox', { name: /device code/ })).not.toBeInTheDocument();
  });

  it('leaves the device code switch off for a paused Codex account', async () => {
    accountsServer([defaultAccount(), codexAccount({ enabled: false })]);
    renderApp('/settings#accounts');
    const gpt = await row('GPT');
    expect(gpt.getByRole('checkbox', { name: 'Log in GPT with a device code' })).toBeDisabled();
  });

  it('says another Codex login runs, on the add form and on the login button', async () => {
    const { api } = accountsServer([defaultAccount(), codexAccount()]);
    api.set('POST /api/v1/accounts/login', () =>
      problem(409, 'codex-login-busy', 'another Codex login is running'),
    );
    api.set(`POST ${CODEX_LOGIN}`, () =>
      problem(409, 'codex-login-busy', 'another Codex login is running'),
    );
    renderApp('/settings#accounts');
    const gpt = await row('GPT');
    await userEvent.click(await gpt.findByRole('button', { name: 'Log in GPT with ChatGPT' }));
    expect(await gpt.findByRole('alert')).toHaveTextContent(CODEX_LOGIN_BUSY_MESSAGE);

    const form = await newAccount();
    await choose(form.getByRole('combobox', { name: 'Account type' }), 'ChatGPT (Codex)');
    await userEvent.click(form.getByRole('button', { name: 'Add and log in with ChatGPT' }));
    expect(await form.findByRole('alert')).toHaveTextContent(CODEX_LOGIN_BUSY_MESSAGE);
    expect(screen.getByRole('dialog', { name: 'New account' })).toBeInTheDocument();
  });

  it('says there is no data yet for an account without limits, and shows its kind', async () => {
    const { api } = accountsServer([defaultAccount(), codexAccount()]);
    api.set('GET /api/v1/accounts/usage', () =>
      json(200, {
        enabled: true,
        items: [
          noNumbers('no-data', {
            accountId: CODEX_ID,
            slug: 'gpt',
            email: 'gpt@example.com',
          }),
        ],
      }),
    );
    renderApp('/settings#accounts');
    const gpt = await row('GPT');
    expect(await gpt.findByText(REASONS['no-data'])).toBeInTheDocument();
    expect(REASONS['no-data']).toMatch(/^No data yet/);
    expect(gpt.getByText('Codex')).toBeInTheDocument();
    expect(gpt.getByText('logged in')).toBeInTheDocument();
    // Codex keeps its own login: no run token to set
    expect(gpt.queryByText('Run token')).not.toBeInTheDocument();
    const claude = await row('Default');
    expect(claude.getByText('Claude')).toBeInTheDocument();
  });

  it('says to log in with ChatGPT when a Codex account has no login', async () => {
    const { api } = accountsServer([defaultAccount(), codexAccount()]);
    api.set('GET /api/v1/accounts/usage', () =>
      json(200, {
        enabled: true,
        items: [noNumbers('no-login', { accountId: CODEX_ID, slug: 'gpt', loggedIn: false })],
      }),
    );
    renderApp('/settings#accounts');
    const gpt = await row('GPT');
    expect(await gpt.findByText('Log in with ChatGPT to see usage.')).toBeInTheDocument();
    expect(gpt.getByText('not logged in')).toBeInTheDocument();
  });
});
