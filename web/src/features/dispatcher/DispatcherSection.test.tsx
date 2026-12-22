import { act, screen, waitFor, within } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { describe, expect, it } from 'vitest';
import { choose } from '../../test/select';
import { configView, defaultConfig } from '../../test/dispatcherFixture';
import { FakeEventSource } from '../../test/eventSource';
import { fakeApi, json, problem, type Handler } from '../../test/fakeApi';
import { EVERYWHERE, knownValueRoutes, optionNames } from '../../test/knownValues';
import { renderApp } from '../../test/renderApp';
import { CONFLICT_MESSAGE, INVALID_MESSAGE } from './DispatcherSection';
import { DISPATCHER_PAGES } from './pages';
import type { DispatcherConfig, DispatcherConfigView } from './queries';

interface Saved {
  version: number;
  config: DispatcherConfig;
}

const account = (slug: string, name: string, enabled = true, kind = 'claude') => ({
  id: `0190a0b0-0000-7000-8000-00000000000${slug.length.toString()}`,
  slug,
  name,
  configDir: null,
  enabled,
  fallback: false,
  limitFiveHour: null,
  limitWeek: null,
  kind,
  hasRunToken: false,
  createdAt: 1,
  updatedAt: 1,
  version: 1,
});

// In-memory daemon for the dispatcher routes; `refuse` answers the next save with a problem.
function dispatcherServer(
  initial: DispatcherConfigView = configView(),
  options: { accounts?: ReturnType<typeof account>[] } = {},
) {
  let view = initial;
  let refuse: Handler | null = null;
  const saves: Saved[] = [];
  const api = fakeApi({
    'GET /api/v1/dispatcher/config': () => json(200, view),
    'PUT /api/v1/dispatcher/config': async (request) => {
      const body = (await request.json()) as Saved;
      saves.push(body);
      if (refuse) {
        const answer = refuse;
        refuse = null;
        return answer(request);
      }
      if (body.version !== view.version) return problem(409, 'version-conflict', 'stale');
      view = { ...view, config: body.config, version: view.version + 1 };
      return json(200, view);
    },
    'GET /api/v1/accounts': () =>
      json(200, {
        items: options.accounts ?? [account('default', 'Default')],
        accountsDir: '/data/accounts',
      }),
  });
  return {
    api,
    saves,
    refuseNext(handler: Handler) {
      refuse = handler;
    },
    change(config: DispatcherConfig) {
      view = { ...view, config, version: view.version + 1 };
    },
    get view() {
      return view;
    },
  };
}

// Problem details with the refused fields, as the daemon sends them.
function invalid(body: Record<string, unknown>): Response {
  return new Response(JSON.stringify(body), {
    status: 422,
    headers: { 'content-type': 'application/problem+json' },
  });
}

// The one live region of the save state, in the header of the settings page.
function statusLine(): HTMLElement {
  const slot = document.querySelector<HTMLElement>('.settings-status-slot');
  if (!slot) throw new Error('the status slot is missing');
  return within(slot).getByRole('status');
}

async function open(page = 'operation') {
  renderApp(`/settings#dispatcher/${page}`);
  return screen.findByRole('form', { name: 'Dispatcher configuration' });
}

function textbox(form: HTMLElement, name: string): HTMLInputElement {
  return within(form).getByRole<HTMLInputElement>('textbox', { name });
}

function combobox(form: HTMLElement, name: string): HTMLInputElement {
  return within(form).getByRole<HTMLInputElement>('combobox', { name });
}

// The shown values of a profile or rule row, such as `profile 2` or `rule 4`, in column order.
function cells(form: HTMLElement, row: string): string[] {
  const item = within(form).getByRole('listitem', { name: row });
  return Array.from(item.querySelectorAll('.dispatcher-cell')).map((cell) => cell.textContent);
}

// Changes a profile or rule in its dialog: text fields are typed over, selects are picked.
async function editRow(form: HTMLElement, opener: string, fields: Record<string, string>) {
  await userEvent.click(within(form).getByRole('button', { name: opener }));
  const dialog = within(screen.getByRole('dialog'));
  for (const [label, value] of Object.entries(fields)) {
    const control = dialog.getByLabelText(label);
    if (control instanceof HTMLButtonElement) {
      await choose(control, value);
    } else {
      await userEvent.clear(control);
      if (value !== '') await userEvent.type(control, value);
    }
  }
  await userEvent.click(dialog.getByRole('button', { name: 'Apply' }));
}

async function save(form: HTMLElement) {
  await userEvent.click(within(form).getByRole('button', { name: 'Save dispatcher settings' }));
}

// Opens the list of the field and gives the values it offers.
async function offered(form: HTMLElement, name: string) {
  await userEvent.clear(combobox(form, name));
  await userEvent.click(combobox(form, name));
  const list = within(form).getByRole('listbox', { name });
  await waitFor(() => {
    expect(optionNames(list).length).toBeGreaterThan(0);
  });
  return optionNames(list);
}

describe('DispatcherSection', () => {
  it('offers the labels in use, the models, the permission modes and the priorities', async () => {
    const { api } = dispatcherServer();
    for (const [route, handler] of Object.entries(knownValueRoutes())) api.set(route, handler);
    const operation = await open();
    for (const name of [
      'Only tickets with label',
      'Never tickets with label',
      'Autopilot exception label',
    ]) {
      expect(await offered(operation, name)).toEqual(EVERYWHERE.labels);
    }
    await userEvent.click(within(operation).getByRole('option', { name: 'docs' }));
    expect(combobox(operation, 'Autopilot exception label').value).toBe('docs');

    const profiles = await screen.findByRole('form', { name: 'Dispatcher configuration' });
    await userEvent.click(
      within(screen.getByRole('navigation', { name: 'Settings sections' })).getByRole('link', {
        name: 'Profiles and rules',
      }),
    );
    await userEvent.click(within(profiles).getByRole('button', { name: 'Edit profile 1' }));
    const profileDialog = screen.getByRole('dialog');
    expect(await offered(profileDialog, 'Model')).toEqual(EVERYWHERE.models);
    await userEvent.click(within(profileDialog).getByRole('option', { name: 'opus' }));
    await userEvent.click(within(profileDialog).getByRole('button', { name: 'Apply' }));
    expect(cells(profiles, 'profile 1')[1]).toBe('opus');

    await userEvent.click(within(profiles).getByRole('button', { name: 'Edit rule 1' }));
    const ruleDialog = screen.getByRole('dialog');
    expect(await offered(ruleDialog, 'Labels (any)')).toEqual(EVERYWHERE.labels);
    await userEvent.click(within(ruleDialog).getByRole('option', { name: 'docs' }));
    expect(await offered(ruleDialog, 'Priority')).toEqual(['urgent', 'high', 'normal', 'low']);
    await userEvent.click(within(ruleDialog).getByRole('option', { name: 'urgent' }));
    await userEvent.click(within(ruleDialog).getByRole('button', { name: 'Apply' }));
    expect(cells(profiles, 'rule 1').slice(0, 2)).toEqual(['docs, ', 'urgent, ']);

    await userEvent.click(
      within(screen.getByRole('navigation', { name: 'Settings sections' })).getByRole('link', {
        name: 'Claude call',
      }),
    );
    expect(await offered(profiles, 'Permission mode')).toEqual(EVERYWHERE.permissionModes);
  });

  it('adds allowed tools from the names the daemon knows or as typed', async () => {
    const { api } = dispatcherServer();
    for (const [route, handler] of Object.entries(knownValueRoutes())) api.set(route, handler);
    const form = await open('claude');
    const tools = textbox(form, 'Allowed tools (one per line)');
    const adder = combobox(form, 'Add a tool');
    await userEvent.type(adder, 'ba');
    const list = within(form).getByRole('listbox', { name: 'Add a tool' });
    await waitFor(() => {
      expect(optionNames(list)).toEqual(['Bash', 'Bash(git diff:*)']);
    });
    await userEvent.keyboard('{ArrowDown}{Enter}');
    expect(tools).toHaveValue('Read\nEdit\nWrite\nBash');
    expect(adder).toHaveValue('');
    // a tool listed already is not offered again
    await userEvent.type(adder, 'rea');
    expect(within(form).queryByRole('listbox', { name: 'Add a tool' })).not.toBeInTheDocument();
    await userEvent.clear(adder);
    await userEvent.type(adder, 'Bash(cargo test:*){Enter}');
    expect(tools).toHaveValue('Read\nEdit\nWrite\nBash\nBash(cargo test:*)');
  });

  it('shows the configuration in force, grouped in sub-pages', async () => {
    dispatcherServer();
    const form = await open();
    const nav = screen.getByRole('navigation', { name: 'Settings sections' });
    const go = (name: string) => userEvent.click(within(nav).getByRole('link', { name }));
    const headings = (...names: string[]) => {
      for (const name of names) {
        expect(within(form).getByRole('heading', { name })).toBeInTheDocument();
      }
    };
    headings('Operation', 'Autopilot');
    expect(within(form).queryByRole('heading', { name: 'Merging' })).not.toBeInTheDocument();
    expect(within(form).getByLabelText('Dispatcher on')).not.toBeChecked();
    expect(textbox(form, 'Parallel tickets (WIP)').value).toBe('1');
    expect(combobox(form, 'Never tickets with label').value).toBe('manual');
    expect(within(form).getByRole('button', { name: 'Save dispatcher settings' })).toBeDisabled();

    await go('Merge and worktrees');
    headings('Merging', 'Worktree setup');
    expect(within(form).getByLabelText('Merge strategy')).toHaveTextContent(
      'Merge commit (all commits stay)',
    );

    await go('Profiles and rules');
    headings('Profiles', 'Escalation ladder', 'Rules');
    expect(cells(form, 'profile 2')[0]).toBe('medium');
    expect(cells(form, 'profile 3')[3]).toBe('150');
    expect(within(form).getByLabelText('Default profile')).toHaveTextContent('medium');
    expect(within(form).getByLabelText('Ladder step 3 profile')).toHaveTextContent('large');
    expect(cells(form, 'rule 4')[2]).toBe('6');
    expect(cells(form, 'rule 2')[4]).toBe('large');

    await go('Account choice');
    headings('Accounts');
    expect(within(form).getByLabelText('Account choice')).toHaveTextContent('Most free capacity');

    await go('Research and planning');
    headings('Research', 'Planning');

    await go('Claude call');
    headings('Claude');
    expect(screen.getByRole('heading', { level: 4, name: 'Confirmation' })).toBeInTheDocument();
  });

  it('shows every group on exactly one sub-page', async () => {
    dispatcherServer();
    await open();
    const all = screen
      .getAllByRole('heading', { level: 4, hidden: true })
      .map((heading) => heading.textContent);
    const planned = DISPATCHER_PAGES.flatMap((page) => page.groups).filter(
      (group) => group !== 'Prompts',
    );
    expect(all.sort()).toEqual([...planned].sort());
    expect(new Set(planned).size).toBe(planned.length);
  });

  it('says that automatic planning plans only Auto tickets', async () => {
    dispatcherServer();
    const form = await open('research');
    expect(
      within(form).getByRole('checkbox', {
        name: 'Plan only Auto tickets that need it automatically',
      }),
    ).not.toBeChecked();
    expect(
      within(form).queryByRole('checkbox', { name: 'Plan tickets that need it automatically' }),
    ).not.toBeInTheDocument();
  });

  it('keeps the edits of a group while another sub-page is shown', async () => {
    dispatcherServer();
    const form = await open();
    const nav = screen.getByRole('navigation', { name: 'Settings sections' });
    await userEvent.type(textbox(form, 'Parallel tickets (WIP)'), '7');
    await userEvent.click(within(nav).getByRole('link', { name: 'Account choice' }));
    expect(screen.getByRole('heading', { level: 2 })).toHaveTextContent(
      'Dispatcher / Account choice',
    );
    expect(within(form).getByLabelText('Parallel tickets (WIP)')).not.toBeVisible();
    await userEvent.click(within(nav).getByRole('link', { name: 'Operation' }));
    expect(textbox(form, 'Parallel tickets (WIP)').value).toBe('17');
  });

  it('marks the sub-page of a refused field in the navigation', async () => {
    const server = dispatcherServer();
    const form = await open();
    await userEvent.type(textbox(form, 'Parallel tickets (WIP)'), '1');
    server.refuseNext(() =>
      invalid({
        type: 'about:blank',
        title: 'Unprocessable Entity',
        status: 422,
        code: 'dispatcher-config-invalid',
        detail: 'the dispatcher configuration has invalid fields',
        errors: [
          { field: 'accountLimitPercent', message: 'must be a whole number from 50 to 100' },
        ],
      }),
    );
    await save(form);
    expect(await within(form).findByText(INVALID_MESSAGE)).toBeInTheDocument();
    const nav = screen.getByRole('navigation', { name: 'Settings sections' });
    expect(
      await within(nav).findByRole('link', { name: /Account choice, has errors/ }),
    ).toBeInTheDocument();
    expect(within(nav).queryByRole('link', { name: /Operation, has errors/ })).toBeNull();
  });

  it('shows the save state in the page header and keeps the button in the footer', async () => {
    dispatcherServer();
    const form = await open();
    const header = document.querySelector<HTMLElement>('.settings-status-slot');
    if (!header) throw new Error('the status slot is missing');
    expect(within(header).getByRole('status')).toHaveTextContent('Nothing to save');
    await userEvent.type(textbox(form, 'Parallel tickets (WIP)'), '3');
    expect(within(header).getByRole('status')).toHaveTextContent('Not saved yet');
    await save(form);
    await waitFor(() => {
      expect(within(header).getByRole('status')).toHaveTextContent('Saved');
    });
    expect(form.querySelector('.settings-footer')).toContainElement(
      within(form).getByRole('button', { name: 'Save dispatcher settings' }),
    );
  });

  describe('a save that is refused', () => {
    const accountLimit = 'Account full from (percent)';

    async function toPage(label: string) {
      await userEvent.click(
        within(screen.getByRole('navigation', { name: 'Settings sections' })).getByRole('link', {
          name: label,
        }),
      );
    }

    it('moves to the first page with a wrong field and focuses it', async () => {
      const server = dispatcherServer();
      const form = await open('accounts');
      const field = textbox(form, accountLimit);
      await userEvent.clear(field);
      await userEvent.type(field, '10');
      await toPage('Operation');
      expect(within(form).queryByLabelText(accountLimit)).not.toBeVisible();

      await save(form);

      expect(screen.getByRole('heading', { level: 2 })).toHaveTextContent(
        'Dispatcher / Account choice',
      );
      expect(field).toBeVisible();
      expect(field).toHaveFocus();
      expect(field).toHaveAttribute('aria-invalid', 'true');
      expect(within(form).getByText('Enter a whole number from 50 to 100.')).toBeInTheDocument();
      expect(server.saves).toHaveLength(0);
    });

    it('moves to the page of a field the daemon refuses and focuses it', async () => {
      const server = dispatcherServer();
      const form = await open();
      await userEvent.type(textbox(form, 'Parallel tickets (WIP)'), '1');
      server.refuseNext(() =>
        invalid({
          type: 'about:blank',
          title: 'Unprocessable Entity',
          status: 422,
          code: 'dispatcher-config-invalid',
          detail: 'the dispatcher configuration has invalid fields',
          errors: [
            { field: 'accountLimitPercent', message: 'must be a whole number from 50 to 100' },
          ],
        }),
      );

      await save(form);

      await waitFor(() => {
        expect(textbox(form, accountLimit)).toHaveFocus();
      });
      expect(screen.getByRole('heading', { level: 2 })).toHaveTextContent(
        'Dispatcher / Account choice',
      );
      expect(within(form).getByText('must be a whole number from 50 to 100')).toBeInTheDocument();
    });

    it('stays on the shown page when it holds a wrong field and focuses that one', async () => {
      dispatcherServer();
      const form = await open();
      const wip = textbox(form, 'Parallel tickets (WIP)');
      await userEvent.clear(wip);
      await userEvent.type(wip, 'many');
      await save(form);
      expect(screen.getByRole('heading', { level: 2 })).toHaveTextContent('Dispatcher / Operation');
      expect(wip).toHaveFocus();
    });

    it('focuses the list of problems of a row in a table', async () => {
      dispatcherServer();
      const form = await open('profiles');
      await editRow(form, 'Edit profile 1', { Name: 'medium' });
      await toPage('Operation');
      await save(form);
      const list = within(form)
        .getByText(/Another profile has this name/)
        .closest('ul');
      expect(screen.getByRole('heading', { level: 2 })).toHaveTextContent('Profiles and rules');
      expect(list).toHaveFocus();
    });

    it('says in the message that the fields and their pages are marked', async () => {
      const server = dispatcherServer();
      const form = await open();
      await userEvent.type(textbox(form, 'Parallel tickets (WIP)'), '1');
      server.refuseNext(() =>
        invalid({
          type: 'about:blank',
          title: 'Unprocessable Entity',
          status: 422,
          code: 'dispatcher-config-invalid',
          detail: 'invalid',
          errors: [
            { field: 'accountLimitPercent', message: 'must be a whole number from 50 to 100' },
          ],
        }),
      );
      await save(form);
      expect(await within(form).findByText(INVALID_MESSAGE)).toBeInTheDocument();
      expect(INVALID_MESSAGE).not.toContain('below');
    });
  });

  it('shows the save state of the form and not of the prompts on the pages of the form', async () => {
    dispatcherServer();
    const form = await open();
    expect(
      within(form).getByRole('button', { name: 'Save dispatcher settings' }),
    ).toBeInTheDocument();
    expect(statusLine()).toHaveTextContent('Nothing to save');
  });

  it('keeps the form footer, error and state off the prompts page', async () => {
    const server = dispatcherServer();
    const form = await open('prompts');
    expect(within(form).queryByRole('button', { name: 'Save dispatcher settings' })).toBeNull();
    expect(form.querySelector('.settings-footer')).toBeNull();
    expect(screen.getByRole('heading', { level: 2 })).toHaveTextContent('Prompts');
    expect(server.saves).toHaveLength(0);
  });

  it('has one live region for the save state', async () => {
    dispatcherServer();
    await open();
    const content = document.querySelector('.settings-content');
    if (!content) throw new Error('the settings content is missing');
    expect(within(content as HTMLElement).getAllByRole('status')).toHaveLength(1);
  });

  it('keeps the confirmation switch, which saves at once, outside of the form', async () => {
    dispatcherServer();
    const form = await open('claude');
    const toggle = await screen.findByRole('checkbox', {
      name: 'Ask for a confirmation before changing commands',
    });
    expect(form).not.toContainElement(toggle);
    expect(screen.getByText('This switch is saved when you change it.')).toBeInTheDocument();
  });

  it('saves an edit on the version it was based on and shows the result', async () => {
    const server = dispatcherServer();
    const form = await open();
    await userEvent.click(within(form).getByLabelText('Dispatcher on'));
    const wip = textbox(form, 'Parallel tickets (WIP)');
    await userEvent.clear(wip);
    await userEvent.type(wip, '3');
    await userEvent.type(textbox(form, 'Window from (HH:MM)'), '18:00');
    await userEvent.type(textbox(form, 'Window to (HH:MM)'), '07:00');
    await choose(within(form).getByLabelText('Merge strategy'), 'Squash (one commit per ticket)');
    expect(statusLine()).toHaveTextContent('Not saved yet');
    await save(form);

    await waitFor(() => {
      expect(statusLine()).toHaveTextContent('Saved');
    });
    expect(server.saves).toHaveLength(1);
    const sent = server.saves[0];
    expect(sent?.version).toBe(1);
    expect(sent?.config).toMatchObject({
      enabled: true,
      wip: 3,
      window: { from: '18:00', to: '07:00' },
      mergeStrategy: 'squash',
      profiles: defaultConfig().profiles,
    });
    expect(server.view.version).toBe(2);
    expect(within(form).getByRole('button', { name: 'Save dispatcher settings' })).toBeDisabled();
  });

  it('keeps wrong numbers from being sent and marks them', async () => {
    const server = dispatcherServer();
    const form = await open();
    const wip = textbox(form, 'Parallel tickets (WIP)');
    await userEvent.clear(wip);
    await userEvent.type(wip, 'many');
    await save(form);
    expect(await within(form).findByText('Enter a whole number from 0.')).toBeInTheDocument();
    expect(wip).toHaveAttribute('aria-invalid', 'true');
    expect(server.saves).toHaveLength(0);

    await userEvent.clear(wip);
    await userEvent.type(wip, '2');
    expect(within(form).queryByText('Enter a whole number from 0.')).not.toBeInTheDocument();
    await save(form);
    await waitFor(() => {
      expect(server.saves).toHaveLength(1);
    });
  });

  it('wants both window times', async () => {
    const server = dispatcherServer();
    const form = await open();
    await userEvent.type(textbox(form, 'Window from (HH:MM)'), '08:00');
    await save(form);
    expect(
      await within(form).findByText('Fill in both times, or leave both empty.'),
    ).toBeInTheDocument();
    expect(server.saves).toHaveLength(0);
  });

  it('shows the fields the daemon refuses and keeps the edits', async () => {
    const server = dispatcherServer();
    const form = await open('profiles');
    await editRow(form, 'Edit profile 2', { Turns: '5' });
    server.refuseNext(() =>
      invalid({
        type: 'about:blank',
        title: 'Unprocessable Entity',
        status: 422,
        code: 'dispatcher-config-invalid',
        detail: 'the dispatcher configuration has invalid fields',
        errors: [
          { field: 'profiles[1].maxTurns', message: 'must be a whole number from 10' },
          { field: 'accountLimitPercent', message: 'must be a whole number from 50 to 100' },
        ],
      }),
    );
    await save(form);

    expect(await within(form).findByText(INVALID_MESSAGE)).toBeInTheDocument();
    expect(within(form).getByText('maxTurns: must be a whole number from 10')).toBeInTheDocument();
    expect(within(form).getByText('must be a whole number from 50 to 100')).toBeInTheDocument();
    expect(cells(form, 'profile 2')[3]).toBe('5');
    await editRow(form, 'Edit profile 2', { Turns: '50' });
    expect(within(form).queryByText(INVALID_MESSAGE)).not.toBeInTheDocument();
  });

  it('marks the fields that need a confirmation and tells how to get it', async () => {
    const server = dispatcherServer();
    const form = await open('claude');
    const command = textbox(form, 'Claude command');
    await userEvent.clear(command);
    await userEvent.type(command, '/opt/claude');
    server.refuseNext(
      () =>
        new Response(
          JSON.stringify({
            type: 'about:blank',
            title: 'Forbidden',
            status: 403,
            code: 'step-up-required',
            detail: 'needs a confirmation',
            errors: [
              { field: 'claude.command', message: 'confirm with `nullradix confirm`' },
              { field: 'claude.allowedTools', message: 'confirm with `nullradix confirm`' },
              { field: 'worktreeSetup', message: 'confirm with `nullradix confirm`' },
            ],
          }),
          { status: 403, headers: { 'content-type': 'application/problem+json' } },
        ),
    );
    await save(form);

    const alerts = await within(form).findAllByText(/nullradix confirm/);
    expect(alerts.length).toBeGreaterThanOrEqual(4);
    expect(command).toHaveAttribute('aria-invalid', 'true');
    expect(command.closest('.setting-row')).toHaveTextContent('confirm with `nullradix confirm`');
    const tools = within(form).getByRole('textbox', { name: /Allowed tools/ });
    expect(tools.closest('.setting-row')).toHaveTextContent('confirm with `nullradix confirm`');
    const steps = within(form).getByRole('list', { name: 'Worktree setup steps', hidden: true });
    expect(steps.parentElement).toHaveTextContent('confirm with `nullradix confirm`');
    expect(within(form).getByText(/The fields that run commands are marked\./)).toBeInTheDocument();
    expect(command).toHaveValue('/opt/claude');
  });

  it('shows that the session is not confirmed and asks for a code to turn the check off', async () => {
    const server = dispatcherServer();
    await open('claude');
    const toggle = await screen.findByRole('checkbox', {
      name: 'Ask for a confirmation before changing commands',
    });
    expect(toggle).toBeChecked();
    expect(screen.getByText(/Not confirmed\./)).toBeInTheDocument();
    await userEvent.click(toggle);
    expect(
      screen.getByText(/nullradix confirm --turn-off .* A confirmed session is not enough/),
    ).toBeInTheDocument();
    // nothing is sent before a code is typed, and the switch stays on until the daemon agrees
    expect(server.api.requests('PUT /api/v1/settings/step-up')).toHaveLength(0);
    expect(toggle).toBeChecked();
    expect(screen.getByRole('button', { name: 'Turn off' })).toBeDisabled();
  });

  it('turns the check off with a fresh code even in a confirmed session', async () => {
    const server = dispatcherServer();
    let required = true;
    server.api.set('GET /api/v1/auth/me', () =>
      json(200, { kind: 'session', elevatedUntil: Date.now() + 600_000 }),
    );
    server.api.set('GET /api/v1/settings/step-up', () => json(200, { required }));
    server.api.set('PUT /api/v1/settings/step-up', () => {
      required = false;
      return json(200, { required });
    });
    await open('claude');
    const toggle = await screen.findByRole('checkbox', {
      name: 'Ask for a confirmation before changing commands',
    });
    await userEvent.click(toggle);
    await userEvent.type(screen.getByRole('textbox', { name: 'Confirmation code' }), ' abc123 ');
    await userEvent.click(screen.getByRole('button', { name: 'Turn off' }));
    await waitFor(() => {
      expect(toggle).not.toBeChecked();
    });
    const [request] = server.api.requests('PUT /api/v1/settings/step-up');
    expect(await request?.json()).toEqual({ required: false, code: 'abc123' });
  });

  it('keeps the check on and says so when the code for turning it off is refused', async () => {
    const server = dispatcherServer();
    server.api.set('PUT /api/v1/settings/step-up', () =>
      problem(401, 'step-up-code-invalid', 'expired'),
    );
    await open('claude');
    const toggle = await screen.findByRole('checkbox', {
      name: 'Ask for a confirmation before changing commands',
    });
    await userEvent.click(toggle);
    await userEvent.type(screen.getByRole('textbox', { name: 'Confirmation code' }), 'bad');
    await userEvent.click(screen.getByRole('button', { name: 'Turn off' }));
    expect(await screen.findByRole('alert')).toHaveTextContent(
      'The code is unknown, expired or no turn-off code. Run nullradix confirm --turn-off again.',
    );
    expect(toggle).toBeChecked();
    // cancelling goes back to the plain confirm form
    await userEvent.click(screen.getByRole('button', { name: 'Cancel' }));
    expect(screen.getByRole('button', { name: 'Confirm' })).toBeInTheDocument();
    expect(screen.queryByRole('alert')).not.toBeInTheDocument();
  });

  it('turns the check on again without a code', async () => {
    const server = dispatcherServer();
    server.api.set('GET /api/v1/settings/step-up', () => json(200, { required: false }));
    server.api.set('PUT /api/v1/settings/step-up', () => json(200, { required: true }));
    await open('claude');
    const toggle = await screen.findByRole('checkbox', {
      name: 'Ask for a confirmation before changing commands',
    });
    await waitFor(() => {
      expect(toggle).not.toBeChecked();
    });
    await userEvent.click(toggle);
    await waitFor(() => {
      expect(server.api.requests('PUT /api/v1/settings/step-up')).toHaveLength(1);
    });
    const [request] = server.api.requests('PUT /api/v1/settings/step-up');
    expect(await request?.json()).toEqual({ required: true });
  });

  it('sends a typed confirmation code and shows when the confirmation ends', async () => {
    const server = dispatcherServer();
    let elevated: number | null = null;
    server.api.set('GET /api/v1/auth/me', () =>
      json(200, { kind: 'session', elevatedUntil: elevated }),
    );
    server.api.set('POST /api/v1/auth/step-up', () => {
      elevated = Date.now() + 600_000;
      return json(200, { elevatedUntil: elevated });
    });
    await open('claude');
    await userEvent.type(
      await screen.findByRole('textbox', { name: 'Confirmation code' }),
      'abc123',
    );
    await userEvent.click(screen.getByRole('button', { name: 'Confirm' }));
    expect(await screen.findByText(/Confirmed until/)).toBeInTheDocument();
    const [request] = server.api.requests('POST /api/v1/auth/step-up');
    expect(await request?.json()).toEqual({ code: 'abc123' });
  });

  it('confirms with Enter in the code box without saving the dispatcher form', async () => {
    const server = dispatcherServer();
    server.api.set('POST /api/v1/auth/step-up', () =>
      json(200, { elevatedUntil: Date.now() + 600_000 }),
    );
    await open('claude');
    const box = await screen.findByRole('textbox', { name: 'Confirmation code' });
    await userEvent.type(box, 'abc123{Enter}');
    await waitFor(() => {
      expect(server.api.requests('POST /api/v1/auth/step-up')).toHaveLength(1);
    });
    expect(server.saves).toHaveLength(0);
  });

  it('follows a renamed profile through the default, the ladder and the rules', async () => {
    const server = dispatcherServer();
    const form = await open('profiles');
    await editRow(form, 'Edit profile 3', { Name: 'huge' });
    expect(cells(form, 'rule 2')[4]).toBe('huge');
    expect(within(form).getByLabelText('Ladder step 3 profile')).toHaveTextContent('huge');
    await save(form);

    await waitFor(() => {
      expect(server.saves).toHaveLength(1);
    });
    const config = server.saves[0]?.config;
    expect(config?.profiles.map((profile) => profile.name)).toEqual(['small', 'medium', 'huge']);
    expect(config?.ladder).toEqual(['small', 'medium', 'huge']);
    expect(config?.rules.map((rule) => rule.profile)).toEqual(['small', 'huge', 'huge', 'huge']);
  });

  it('empties the references of a removed profile and asks for new ones', async () => {
    const server = dispatcherServer();
    const form = await open('profiles');
    await userEvent.click(within(form).getByRole('button', { name: 'Remove profile 3' }));
    expect(within(form).queryByRole('listitem', { name: 'profile 3' })).not.toBeInTheDocument();
    expect(within(form).queryByLabelText('Ladder step 3 profile')).not.toBeInTheDocument();
    expect(cells(form, 'rule 2')[4]).toBe('-');

    await save(form);
    expect((await within(form).findAllByText(/Pick a profile./)).length).toBeGreaterThanOrEqual(3);
    expect(server.saves).toHaveLength(0);

    for (const rule of [2, 3, 4]) {
      await editRow(form, `Edit rule ${String(rule)}`, { Profile: 'medium' });
    }
    await save(form);
    await waitFor(() => {
      expect(server.saves).toHaveLength(1);
    });
    expect(server.saves[0]?.config.rules.map((rule) => rule.profile)).toEqual([
      'small',
      'medium',
      'medium',
      'medium',
    ]);
  });

  it('adds and removes profiles, ladder steps and rules and moves profiles', async () => {
    const server = dispatcherServer();
    const form = await open('profiles');
    await userEvent.click(within(form).getByRole('button', { name: 'Move profile 1 down' }));
    expect(cells(form, 'profile 1')[0]).toBe('medium');
    expect(within(form).getByRole('button', { name: 'Move profile 3 down' })).toBeDisabled();

    await editRow(form, 'Add profile', { Name: 'tiny' });
    await userEvent.click(within(form).getByRole('button', { name: 'Add step' }));
    expect(within(form).getByLabelText('Ladder step 4 profile')).toHaveTextContent('tiny');
    await userEvent.click(within(form).getByRole('button', { name: 'Remove ladder step 1' }));

    await editRow(form, 'Add rule', { 'Labels (any)': 'quick, easy' });
    await userEvent.click(within(form).getByRole('button', { name: 'Move rule 5 up' }));
    await userEvent.click(within(form).getByRole('button', { name: 'Remove rule 1' }));
    await save(form);

    await waitFor(() => {
      expect(server.saves).toHaveLength(1);
    });
    const config = server.saves[0]?.config;
    expect(config?.profiles.map((profile) => profile.name)).toEqual([
      'medium',
      'small',
      'large',
      'tiny',
    ]);
    expect(config?.profiles[3]).toMatchObject({ maxTurns: 80, timeoutMinutes: 60 });
    expect(config?.ladder).toEqual(['medium', 'large', 'tiny']);
    expect(config?.rules).toHaveLength(4);
    expect(config?.rules[2]?.when.labels).toEqual(['quick', 'easy']);
  });

  it('asks for a condition and a profile on every rule', async () => {
    const server = dispatcherServer();
    const form = await open('profiles');
    await editRow(form, 'Add rule', {});
    await save(form);
    expect(await within(form).findByText('when: Set at least one condition.')).toBeInTheDocument();
    expect(server.saves).toHaveLength(0);
  });

  it('picks accounts for profiles and rules in the order they were ticked', async () => {
    const server = dispatcherServer(configView(), {
      accounts: [
        account('default', 'Default'),
        account('max', 'Max'),
        account('work', 'Work', false),
      ],
    });
    const form = await open('profiles');
    await within(form).findByRole('listitem', { name: 'profile 3' });
    await userEvent.click(within(form).getByRole('button', { name: 'Edit profile 3' }));
    const picker = within(screen.getByRole('dialog')).getByRole('group', { name: 'Accounts' });
    expect(within(picker).getByText('any')).toBeInTheDocument();
    await userEvent.click(within(picker).getByText('any'));
    await userEvent.click(within(picker).getByLabelText('Accounts: Work'));
    await userEvent.click(within(picker).getByLabelText('Accounts: Max'));
    expect(within(picker).getByText('Work, Max')).toBeInTheDocument();
    expect(within(picker).getByText('off')).toBeInTheDocument();
    await userEvent.click(screen.getByRole('button', { name: 'Apply' }));
    expect(cells(form, 'profile 3')[5]).toBe('Work, Max');
    await userEvent.click(within(form).getByRole('button', { name: 'Edit rule 1' }));
    const rulePicker = within(screen.getByRole('dialog')).getByRole('group', { name: 'Accounts' });
    await userEvent.click(within(rulePicker).getByText('as profile'));
    await userEvent.click(within(rulePicker).getByLabelText('Accounts: Max'));
    await userEvent.click(screen.getByRole('button', { name: 'Apply' }));
    await save(form);

    await waitFor(() => {
      expect(server.saves).toHaveLength(1);
    });
    const config = server.saves[0]?.config;
    expect(config?.profiles[2]?.accounts).toEqual(['work', 'max']);
    expect(config?.rules[0]?.accounts).toEqual(['max']);
  });

  it('closes an open account list on Escape and keeps the dialog', async () => {
    dispatcherServer();
    const form = await open('profiles');
    await userEvent.click(await within(form).findByRole('button', { name: 'Edit profile 1' }));
    const dialog = screen.getByRole('dialog');
    const picker = within(dialog).getByRole('group', { name: 'Accounts' });
    await userEvent.click(within(picker).getByText('any'));
    expect(picker).toHaveAttribute('open');
    await userEvent.keyboard('{Escape}');
    expect(picker).not.toHaveAttribute('open');
    expect(dialog).toBeInTheDocument();
    await userEvent.keyboard('{Escape}');
    expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
  });

  it('keeps an account that is gone visible so it can be unticked', async () => {
    const config = defaultConfig();
    if (config.profiles[0]) config.profiles[0].accounts = ['gone'];
    dispatcherServer(configView(config));
    const form = await open('profiles');
    expect(
      (await within(form).findByRole('listitem', { name: 'profile 1' })).textContent,
    ).toContain('gone');
    await userEvent.click(within(form).getByRole('button', { name: 'Edit profile 1' }));
    const picker = within(screen.getByRole('dialog')).getByRole('group', { name: 'Accounts' });
    expect(within(picker).getByText('unknown')).toBeInTheDocument();
    await userEvent.click(within(picker).getByLabelText('Accounts: gone'));
    expect(within(picker).getByText('any')).toBeInTheDocument();
  });

  it('reports a stale version and loads the new one on request', async () => {
    const server = dispatcherServer();
    const form = await open();
    await userEvent.click(within(form).getByLabelText('Dispatcher on'));
    const other = defaultConfig();
    other.wip = 7;
    server.change(other);
    await save(form);

    expect(await within(form).findByText(CONFLICT_MESSAGE)).toBeInTheDocument();
    expect(textbox(form, 'Parallel tickets (WIP)').value).toBe('1');
    await userEvent.click(within(form).getByRole('button', { name: 'Reload' }));
    await waitFor(() => {
      expect(textbox(form, 'Parallel tickets (WIP)').value).toBe('7');
    });
    expect(within(form).getByLabelText('Dispatcher on')).not.toBeChecked();
    expect(within(form).queryByText(CONFLICT_MESSAGE)).not.toBeInTheDocument();
  });

  it('adopts a change from elsewhere while nothing is being edited', async () => {
    const server = dispatcherServer();
    const form = await open();
    await waitFor(() => {
      expect(FakeEventSource.instances).not.toHaveLength(0);
    });
    const other = defaultConfig();
    other.wip = 4;
    server.change(other);
    act(() => {
      FakeEventSource.latest().emit(
        'change',
        { seq: 5, entity: 'dispatcher-config', entityId: 'x', op: 'update', at: 2 },
        '5',
      );
    });
    await waitFor(() => {
      expect(textbox(form, 'Parallel tickets (WIP)').value).toBe('4');
    });
  });

  it('keeps unsaved edits and says so when the configuration changed elsewhere', async () => {
    const server = dispatcherServer();
    const form = await open();
    await waitFor(() => {
      expect(FakeEventSource.instances).not.toHaveLength(0);
    });
    await userEvent.type(textbox(form, 'Window from (HH:MM)'), '09:00');
    const other = defaultConfig();
    other.wip = 4;
    server.change(other);
    act(() => {
      FakeEventSource.latest().emit(
        'change',
        { seq: 5, entity: 'dispatcher-config', entityId: 'x', op: 'update', at: 2 },
        '5',
      );
    });
    expect(
      await within(form).findByText('The configuration was changed elsewhere.', { exact: false }),
    ).toBeInTheDocument();
    expect(textbox(form, 'Window from (HH:MM)').value).toBe('09:00');
    expect(textbox(form, 'Parallel tickets (WIP)').value).toBe('1');
  });

  it('edits the worktree setup: add, order, remove and save', async () => {
    const server = dispatcherServer(
      configView({
        ...defaultConfig(),
        worktreeSetup: [{ cwd: '.', run: 'npm ci' }],
      }),
    );
    const form = await open('merging');
    expect(textbox(form, 'Setup step 1 command').value).toBe('npm ci');
    expect(textbox(form, 'Setup timeout (minutes)').value).toBe('15');
    await userEvent.click(within(form).getByRole('button', { name: 'Add setup step' }));
    await userEvent.type(textbox(form, 'Setup step 2 folder'), 'web');
    await userEvent.type(textbox(form, 'Setup step 2 command'), 'npm run build');
    await userEvent.click(within(form).getByRole('button', { name: 'Move setup step 2 up' }));
    expect(textbox(form, 'Setup step 1 command').value).toBe('npm run build');
    await userEvent.click(within(form).getByRole('button', { name: 'Remove setup step 2' }));
    await userEvent.click(within(form).getByRole('button', { name: 'Add setup step' }));
    await userEvent.type(textbox(form, 'Setup step 2 command'), 'npm test');
    await save(form);
    await waitFor(() => {
      expect(server.saves).toHaveLength(1);
    });
    expect(server.saves[0]?.config.worktreeSetup).toEqual([
      { cwd: 'web', run: 'npm run build' },
      { cwd: '.', run: 'npm test' },
    ]);
  });

  it('edits the project checks: add, mark advisory, order, remove and save', async () => {
    const server = dispatcherServer(
      configView({
        ...defaultConfig(),
        checks: [{ cwd: '.', run: 'cargo test', required: true, timeoutMinutes: 30 }],
      }),
    );
    const form = await open('merging');
    expect(textbox(form, 'Check 1 command').value).toBe('cargo test');
    expect(textbox(form, 'Check 1 timeout in minutes').value).toBe('30');
    expect(within(form).getByRole('checkbox', { name: 'Check 1 required' })).toBeChecked();
    await userEvent.click(within(form).getByRole('button', { name: 'Add check' }));
    await userEvent.type(textbox(form, 'Check 2 folder'), 'web');
    await userEvent.type(textbox(form, 'Check 2 command'), 'npm run lint');
    await userEvent.click(within(form).getByRole('checkbox', { name: 'Check 2 required' }));
    await userEvent.clear(textbox(form, 'Check 2 timeout in minutes'));
    await userEvent.type(textbox(form, 'Check 2 timeout in minutes'), '5');
    await userEvent.click(within(form).getByRole('button', { name: 'Move check 2 up' }));
    expect(textbox(form, 'Check 1 command').value).toBe('npm run lint');
    await userEvent.click(within(form).getByRole('button', { name: 'Add check' }));
    await userEvent.type(textbox(form, 'Check 3 command'), 'gone');
    await userEvent.click(within(form).getByRole('button', { name: 'Remove check 3' }));
    await save(form);
    await waitFor(() => {
      expect(server.saves).toHaveLength(1);
    });
    expect(server.saves[0]?.config.checks).toEqual([
      { cwd: 'web', run: 'npm run lint', required: false, timeoutMinutes: 5 },
      { cwd: '.', run: 'cargo test', required: true, timeoutMinutes: 30 },
    ]);
  });

  it('refuses a check without a command or over its limit before saving', async () => {
    const server = dispatcherServer();
    const form = await open('merging');
    await userEvent.click(within(form).getByRole('button', { name: 'Add check' }));
    await userEvent.clear(textbox(form, 'Check 1 timeout in minutes'));
    await userEvent.type(textbox(form, 'Check 1 timeout in minutes'), '300');
    await save(form);
    expect(await within(form).findByText('run: Enter a command.')).toBeInTheDocument();
    expect(
      within(form).getByText('timeoutMinutes: Enter a whole number from 1 to 240.'),
    ).toBeInTheDocument();
    expect(server.saves).toHaveLength(0);
  });

  it('wants a command in every setup step and shows the folder the daemon refuses', async () => {
    const server = dispatcherServer();
    const form = await open('merging');
    await userEvent.click(within(form).getByRole('button', { name: 'Add setup step' }));
    await save(form);
    expect(await within(form).findByText('run: Enter a command.')).toBeInTheDocument();
    expect(server.saves).toHaveLength(0);
    await userEvent.type(textbox(form, 'Setup step 1 command'), 'make');
    server.refuseNext(() =>
      invalid({
        type: 'about:blank',
        title: 'Unprocessable Entity',
        status: 422,
        code: 'dispatcher-config-invalid',
        detail: 'the dispatcher configuration has invalid fields',
        errors: [{ field: 'worktreeSetup[0].cwd', message: 'leaves the worktree' }],
      }),
    );
    await save(form);
    expect(await within(form).findByText('cwd: leaves the worktree')).toBeInTheDocument();
  });

  it('says so when the settings cannot be loaded', async () => {
    fakeApi({ 'GET /api/v1/dispatcher/config': () => problem(500, 'internal', 'boom') });
    renderApp('/settings#dispatcher');
    expect(await screen.findByText('Could not load the dispatcher settings.')).toBeInTheDocument();
  });
});

describe('DispatcherSection agents', () => {
  const ACCOUNTS = [account('default', 'Default'), account('gpt', 'GPT', true, 'codex')];

  // the names of the options a select or list offers right now
  async function optionList(): Promise<string[]> {
    const options = await screen.findAllByRole('option');
    return options.map((option) => option.textContent);
  }

  async function profileDialog(opener = 'Edit profile 1') {
    const form = await open('profiles');
    await within(form).findByRole('listitem', { name: 'profile 1' });
    await userEvent.click(within(form).getByRole('button', { name: opener }));
    return { form, dialog: within(screen.getByRole('dialog')) };
  }

  it('offers the models and efforts of the agent of the profile', async () => {
    const { api } = dispatcherServer(configView(), { accounts: ACCOUNTS });
    for (const [route, handler] of Object.entries(knownValueRoutes())) api.set(route, handler);
    const { dialog } = await profileDialog('Edit profile 3');
    expect(await offered(screen.getByRole('dialog'), 'Model')).toEqual(EVERYWHERE.models);
    await userEvent.click(dialog.getByLabelText('Effort'));
    expect(await optionList()).toEqual(['Default', 'low', 'medium', 'high', 'xhigh', 'max']);
    await userEvent.keyboard('{Escape}');

    await choose(dialog.getByLabelText('Agent'), 'Codex');
    // the Claude model is dropped with the agent, a level both know stays
    expect(combobox(screen.getByRole('dialog'), 'Model').value).toBe('');
    await userEvent.click(combobox(screen.getByRole('dialog'), 'Model'));
    expect(screen.queryByRole('option', { name: 'sonnet' })).not.toBeInTheDocument();
    await userEvent.click(dialog.getByLabelText('Effort'));
    expect(await optionList()).toEqual([
      'Default',
      'low',
      'medium',
      'high',
      'xhigh',
      'max (runs as xhigh)',
    ]);
    expect(dialog.getByLabelText('Effort')).toHaveTextContent('max (runs as xhigh)');
  });

  it('sends the agent, the typed Codex model and the fallback', async () => {
    const server = dispatcherServer(configView(), { accounts: ACCOUNTS });
    const { form, dialog } = await profileDialog('Edit profile 3');
    await choose(dialog.getByLabelText('Agent'), 'Codex');
    await userEvent.type(combobox(screen.getByRole('dialog'), 'Model'), 'gpt-5.5');
    await choose(dialog.getByLabelText('Fallback profile'), 'small');
    await userEvent.click(dialog.getByRole('button', { name: 'Apply' }));
    await save(form);
    await waitFor(() => {
      expect(server.saves).toHaveLength(1);
    });
    expect(server.saves[0]?.config.profiles[2]).toMatchObject({
      name: 'large',
      agent: 'codex',
      model: 'gpt-5.5',
      fallback: 'small',
    });
  });

  it('lists the accounts of the agent only and drops the ticked ones of the other', async () => {
    dispatcherServer(configView(), { accounts: ACCOUNTS });
    const { dialog } = await profileDialog();
    const picker = dialog.getByRole('group', { name: 'Accounts' });
    await userEvent.click(within(picker).getByText('any'));
    expect(within(picker).getByLabelText('Accounts: Default')).toBeInTheDocument();
    expect(within(picker).queryByLabelText('Accounts: GPT')).not.toBeInTheDocument();
    await userEvent.click(within(picker).getByLabelText('Accounts: Default'));
    expect(picker.querySelector('summary')).toHaveTextContent('Default');

    await choose(dialog.getByLabelText('Agent'), 'Codex');
    const codexPicker = dialog.getByRole('group', { name: 'Accounts' });
    expect(within(codexPicker).getByText('any')).toBeInTheDocument();
    await userEvent.click(within(codexPicker).getByText('any'));
    expect(within(codexPicker).getByLabelText('Accounts: GPT')).toBeInTheDocument();
    expect(within(codexPicker).queryByLabelText('Accounts: Default')).not.toBeInTheDocument();
  });

  it('lists the accounts of the agent of the profile in a rule', async () => {
    const config = defaultConfig();
    const first = config.profiles[0];
    if (!first) throw new Error('the fixture has profiles');
    first.agent = 'codex';
    dispatcherServer(configView(config), { accounts: ACCOUNTS });
    const form = await open('profiles');
    await within(form).findByRole('listitem', { name: 'rule 1' });
    await userEvent.click(within(form).getByRole('button', { name: 'Edit rule 1' }));
    const picker = within(screen.getByRole('dialog')).getByRole('group', { name: 'Accounts' });
    await userEvent.click(within(picker).getByText('as profile'));
    expect(within(picker).getByLabelText('Accounts: GPT')).toBeInTheDocument();
    expect(within(picker).queryByLabelText('Accounts: Default')).not.toBeInTheDocument();
  });

  it('leaves the profile itself out of its fallback choices', async () => {
    dispatcherServer(configView(), { accounts: ACCOUNTS });
    const { dialog } = await profileDialog('Edit profile 2');
    await userEvent.click(dialog.getByLabelText('Fallback profile'));
    expect(await optionList()).toEqual(['None', 'small', 'large']);
  });

  it('leaves out the profiles that have a fallback of their own', async () => {
    const config = defaultConfig();
    const [small] = config.profiles;
    if (!small) throw new Error('the fixture has profiles');
    small.fallback = 'large';
    dispatcherServer(configView(config), { accounts: ACCOUNTS });
    const { dialog } = await profileDialog('Edit profile 2');
    await userEvent.click(dialog.getByLabelText('Fallback profile'));
    expect(await optionList()).toEqual(['None', 'large']);
  });

  it('marks the codex arguments for a refused argument of the list', async () => {
    const server = dispatcherServer();
    const form = await open('claude');
    await userEvent.type(textbox(form, 'Codex extra arguments (one per line)'), '--a{Enter}--b');
    server.refuseNext(() =>
      invalid({
        type: 'about:blank',
        title: 'Unprocessable Entity',
        status: 422,
        code: 'dispatcher-config-invalid',
        detail: 'the dispatcher configuration has invalid fields',
        errors: [{ field: 'codex.extraArgs[1]', message: 'is longer than 512 characters' }],
      }),
    );
    await save(form);
    const args = textbox(form, 'Codex extra arguments (one per line)');
    expect(await within(form).findByText('is longer than 512 characters')).toBeInTheDocument();
    expect(args).toHaveAttribute('aria-invalid', 'true');
  });

  describe('the accounts of a rule follow the agent of its profile', () => {
    function ruleOnSmall() {
      const config = defaultConfig();
      const rule = config.rules[0];
      if (!rule) throw new Error('the fixture has rules');
      rule.accounts = ['default'];
      return dispatcherServer(configView(config), { accounts: ACCOUNTS });
    }

    it('drops the accounts of the other kind when the agent of the profile changes', async () => {
      const server = ruleOnSmall();
      const { form, dialog } = await profileDialog('Edit profile 1');
      await choose(dialog.getByLabelText('Agent'), 'Codex');
      await userEvent.click(dialog.getByRole('button', { name: 'Apply' }));
      await save(form);
      await waitFor(() => {
        expect(server.saves).toHaveLength(1);
      });
      expect(server.saves[0]?.config.rules[0]).toMatchObject({ profile: 'small', accounts: [] });
      expect(server.saves[0]?.config.rules[1]?.accounts).toEqual([]);
    });

    it('drops the accounts of the other kind when the rule takes another profile', async () => {
      const config = defaultConfig();
      const [, medium] = config.profiles;
      if (!medium) throw new Error('the fixture has profiles');
      medium.agent = 'codex';
      const rule = config.rules[0];
      if (!rule) throw new Error('the fixture has rules');
      rule.accounts = ['default'];
      const server = dispatcherServer(configView(config), { accounts: ACCOUNTS });
      const form = await open('profiles');
      await within(form).findByRole('listitem', { name: 'rule 1' });
      await userEvent.click(within(form).getByRole('button', { name: 'Edit rule 1' }));
      const dialog = within(screen.getByRole('dialog'));
      expect(dialog.getByRole('group', { name: 'Accounts' })).toHaveTextContent('Default');
      await choose(dialog.getByLabelText('Profile'), 'medium');
      expect(dialog.getByRole('group', { name: 'Accounts' })).toHaveTextContent('as profile');
      await userEvent.click(dialog.getByRole('button', { name: 'Apply' }));
      await save(form);
      await waitFor(() => {
        expect(server.saves).toHaveLength(1);
      });
      expect(server.saves[0]?.config.rules[0]).toMatchObject({ profile: 'medium', accounts: [] });
    });
  });

  it('shows the profile that is missing as it is', async () => {
    const config = defaultConfig();
    const last = config.profiles[2];
    if (!last) throw new Error('the fixture has profiles');
    last.fallback = 'gone';
    dispatcherServer(configView(config), { accounts: ACCOUNTS });
    const { dialog } = await profileDialog('Edit profile 3');
    expect(dialog.getByLabelText('Fallback profile')).toHaveTextContent('(missing: gone)');
  });

  it('maps a refused agent or fallback to the row of its profile', async () => {
    const server = dispatcherServer(configView(), { accounts: ACCOUNTS });
    const form = await open('profiles');
    await editRow(form, 'Edit profile 2', { Turns: '55' });
    server.refuseNext(() =>
      invalid({
        type: 'about:blank',
        title: 'Unprocessable Entity',
        status: 422,
        code: 'dispatcher-config-invalid',
        detail: 'the dispatcher configuration has invalid fields',
        errors: [
          { field: 'profiles[1].agent', message: 'no Codex account is set up' },
          { field: 'profiles[2].fallback', message: 'cannot be the profile itself' },
        ],
      }),
    );
    await save(form);
    const second = within(await within(form).findByRole('listitem', { name: 'profile 2' }));
    expect(await second.findByText('agent: no Codex account is set up')).toBeInTheDocument();
    const third = within(within(form).getByRole('listitem', { name: 'profile 3' }));
    expect(third.getByText('fallback: cannot be the profile itself')).toBeInTheDocument();
    expect(second.queryByText(/cannot be the profile itself/)).not.toBeInTheDocument();
  });

  describe('the Codex settings', () => {
    const stepUp = () =>
      new Response(
        JSON.stringify({
          type: 'about:blank',
          title: 'Forbidden',
          status: 403,
          code: 'step-up-required',
          detail: 'needs a confirmation',
          errors: [
            { field: 'codex.command', message: 'confirm with `nullradix confirm`' },
            { field: 'codex.extraArgs', message: 'confirm with `nullradix confirm`' },
          ],
        }),
        { status: 403, headers: { 'content-type': 'application/problem+json' } },
      );

    it('shows the block next to the Claude call and keeps its values through a save', async () => {
      const server = dispatcherServer();
      const form = await open('claude');
      expect(textbox(form, 'Claude command')).toBeInTheDocument();
      expect(textbox(form, 'Codex command')).toHaveValue('codex');
      expect(combobox(form, 'Codex model')).toHaveValue('default');
      expect(textbox(form, 'Codex extra arguments (one per line)')).toHaveValue('');

      await userEvent.clear(textbox(form, 'Codex command'));
      await userEvent.type(textbox(form, 'Codex command'), '/opt/codex');
      await userEvent.clear(combobox(form, 'Codex model'));
      await userEvent.type(combobox(form, 'Codex model'), 'gpt-5.5');
      await userEvent.type(
        textbox(form, 'Codex extra arguments (one per line)'),
        '--search{Enter}-c x=1{Enter}',
      );
      await choose(within(form).getByLabelText('Codex effort'), 'xhigh');
      await save(form);
      await waitFor(() => {
        expect(server.saves).toHaveLength(1);
      });
      expect(server.saves[0]?.config.codex).toEqual({
        command: '/opt/codex',
        model: 'gpt-5.5',
        effort: 'xhigh',
        extraArgs: ['--search', '-c x=1'],
      });
      // what the daemon stored comes back into the fields
      await waitFor(() => {
        expect(textbox(form, 'Codex command')).toHaveValue('/opt/codex');
      });
      expect(textbox(form, 'Codex extra arguments (one per line)')).toHaveValue('--search\n-c x=1');
    });

    it('asks for the confirmation of the command like the Claude command', async () => {
      const server = dispatcherServer();
      const form = await open('claude');
      const command = textbox(form, 'Codex command');
      await userEvent.clear(command);
      await userEvent.type(command, '/opt/codex');
      await userEvent.type(textbox(form, 'Codex extra arguments (one per line)'), '--search');
      server.refuseNext(stepUp);
      await save(form);

      expect(await within(form).findAllByText(/nullradix confirm/)).toHaveLength(2 + 1);
      expect(command).toHaveAttribute('aria-invalid', 'true');
      expect(command.closest('.setting-row')).toHaveTextContent('confirm with `nullradix confirm`');
      const args = textbox(form, 'Codex extra arguments (one per line)');
      expect(args.closest('.setting-row')).toHaveTextContent('confirm with `nullradix confirm`');
      expect(
        within(form).getByText(/The fields that run commands are marked\./),
      ).toBeInTheDocument();
      expect(command).toHaveValue('/opt/codex');
    });

    it('shows a refused Codex command on its own field', async () => {
      const server = dispatcherServer();
      const form = await open('claude');
      await userEvent.type(textbox(form, 'Codex command'), 'x');
      server.refuseNext(() =>
        invalid({
          type: 'about:blank',
          title: 'Unprocessable Entity',
          status: 422,
          code: 'dispatcher-config-invalid',
          detail: 'the dispatcher configuration has invalid fields',
          errors: [{ field: 'codex.command', message: 'must not be empty or contain a newline' }],
        }),
      );
      await save(form);
      const command = textbox(form, 'Codex command');
      expect(
        await within(form).findByText('must not be empty or contain a newline'),
      ).toBeInTheDocument();
      expect(command).toHaveAttribute('aria-invalid', 'true');
      expect(command.closest('.setting-row')).toHaveTextContent('must not be empty');
      expect(textbox(form, 'Claude command')).not.toHaveAttribute('aria-invalid', 'true');
    });
  });

  it('shows the agent and the fallback of a profile in its row', async () => {
    const config = defaultConfig();
    const [small, medium] = config.profiles;
    if (!small || !medium) throw new Error('the fixture has profiles');
    medium.agent = 'codex';
    medium.fallback = 'small';
    dispatcherServer(configView(config), { accounts: ACCOUNTS });
    const form = await open('profiles');
    const first = within(await within(form).findByRole('listitem', { name: 'profile 1' }));
    expect(first.getByText('Claude')).toBeInTheDocument();
    expect(first.queryByText(/^fallback:/)).not.toBeInTheDocument();
    const second = within(within(form).getByRole('listitem', { name: 'profile 2' }));
    expect(second.getByText('Codex')).toBeInTheDocument();
    expect(second.getByText('fallback: small')).toBeInTheDocument();
    // the cells of the table keep their order and text
    expect(cells(form, 'profile 2')[0]).toBe('medium');
  });
});

describe('the Codex models in the dispatcher settings', () => {
  const ACCOUNTS = [account('default', 'Default'), account('gpt', 'GPT', true, 'codex')];
  const MODELS = [
    {
      slug: 'gpt-6.2-sol',
      name: 'GPT-6.2 Sol',
      efforts: ['low', 'medium', 'high', 'xhigh', 'max', 'ultra'],
      defaultEffort: 'medium',
    },
    { slug: 'gpt-6.1', name: 'GPT-6.1', efforts: ['low', 'high'], defaultEffort: null },
  ];
  const OFFERED = ['default', 'gpt-6.2-sol GPT-6.2 Sol', 'gpt-6.1 GPT-6.1'];
  const ALL = ['Default', 'low', 'medium', 'high', 'xhigh', 'max'];
  // the levels for a model that does not name `max`
  const AS_XHIGH = [...ALL.slice(0, -1), 'max (runs as xhigh)'];
  const UNLISTED = 'Not in the list of Codex models.';

  // profile 2 runs Codex, the other two stay with Claude
  function codexServer(
    change: (config: DispatcherConfig) => void = () => undefined,
    models = MODELS,
  ) {
    const config = defaultConfig();
    const medium = config.profiles[1];
    if (!medium) throw new Error('the fixture has profiles');
    medium.agent = 'codex';
    medium.model = null;
    medium.effort = null;
    change(config);
    const server = dispatcherServer(configView(config), { accounts: ACCOUNTS });
    for (const [route, handler] of Object.entries(knownValueRoutes()))
      server.api.set(route, handler);
    server.api.set('GET /api/v1/known-values', () =>
      json(200, { ...EVERYWHERE, codexModels: models }),
    );
    return server;
  }

  async function profile(number: number) {
    const form = await open('profiles');
    await within(form).findByRole('listitem', { name: 'profile 1' });
    await userEvent.click(
      within(form).getByRole('button', { name: `Edit profile ${String(number)}` }),
    );
    const element = screen.getByRole('dialog');
    return { form, element, dialog: within(element) };
  }

  async function efforts(select: HTMLElement): Promise<string[]> {
    await userEvent.click(select);
    // the lists of the other fields are hidden, so these are the options of the select
    const options = await screen.findAllByRole('option');
    const names = options.map((option) => option.textContent);
    await userEvent.keyboard('{Escape}');
    return names;
  }

  // waits until the list of the field shows what the daemon knows
  async function loaded(field: HTMLElement, option = /gpt-6\.1/) {
    await userEvent.click(field);
    await screen.findByRole('option', { name: option });
    await userEvent.tab();
  }

  async function retype(field: HTMLElement, text: string) {
    await userEvent.clear(field);
    await userEvent.type(field, text);
    await userEvent.tab();
  }

  it('offers the catalog for a Codex profile and the aliases for a Claude one', async () => {
    codexServer();
    const codex = await profile(2);
    expect(await offered(codex.element, 'Model')).toEqual(OFFERED);
    await userEvent.tab();
    await userEvent.click(codex.dialog.getByRole('button', { name: 'Cancel' }));
    await userEvent.click(within(codex.form).getByRole('button', { name: 'Edit profile 1' }));
    expect(await offered(screen.getByRole('dialog'), 'Model')).toEqual(EVERYWHERE.models);
  });

  it('offers the efforts the chosen model lists and never ultra', async () => {
    codexServer();
    const { element, dialog } = await profile(2);
    const model = combobox(element, 'Model');
    const effort = dialog.getByLabelText('Effort');
    await loaded(model);

    await retype(model, 'gpt-6.1');
    expect(await efforts(effort)).toEqual(['Default', 'low', 'high']);
    await retype(model, 'gpt-6.2-sol');
    expect(await efforts(effort)).toEqual(ALL);
    await retype(model, 'default');
    expect(await efforts(effort)).toEqual(AS_XHIGH);
    await retype(model, 'gpt-9');
    expect(await efforts(effort)).toEqual(AS_XHIGH);
  });

  it('keeps a chosen effort the new model lacks and says so', async () => {
    const server = codexServer();
    const { form, element, dialog } = await profile(2);
    const effort = dialog.getByLabelText('Effort');
    await loaded(combobox(element, 'Model'));
    await choose(effort, 'max (runs as xhigh)');

    await retype(combobox(element, 'Model'), 'gpt-6.1');
    expect(effort).toHaveTextContent('max (not supported by the model, runs as xhigh)');
    expect(await efforts(effort)).toEqual([
      'Default',
      'low',
      'high',
      'max (not supported by the model, runs as xhigh)',
    ]);
    await userEvent.click(dialog.getByRole('button', { name: 'Apply' }));
    await save(form);
    await waitFor(() => {
      expect(server.saves).toHaveLength(1);
    });
    expect(server.saves[0]?.config.profiles[1]).toMatchObject({ model: 'gpt-6.1', effort: 'max' });
  });

  it('marks a typed model that is not in the list', async () => {
    codexServer();
    const { element, dialog } = await profile(2);
    const model = combobox(element, 'Model');

    await retype(model, 'gpt-9');
    expect(await dialog.findByText(UNLISTED)).toBeInTheDocument();
    expect(model).toHaveAccessibleDescription(UNLISTED);
    // the start of a listed name is no listed name
    await retype(model, 'gpt-6');
    expect(dialog.getByText(UNLISTED)).toBeInTheDocument();
    for (const listed of ['gpt-6.1', 'default']) {
      await retype(model, listed);
      expect(dialog.queryByText(UNLISTED)).not.toBeInTheDocument();
    }
  });

  it('marks nothing and offers nothing without a list', async () => {
    codexServer(undefined, []);
    const claude = await profile(1);
    await loaded(combobox(claude.element, 'Model'), /sonnet/);
    await userEvent.click(claude.dialog.getByRole('button', { name: 'Cancel' }));
    await userEvent.click(within(claude.form).getByRole('button', { name: 'Edit profile 2' }));
    const element = screen.getByRole('dialog');
    const dialog = within(element);
    const model = combobox(element, 'Model');

    await userEvent.type(model, 'gpt-9');
    expect(model).toHaveValue('gpt-9');
    expect(dialog.queryByRole('option')).not.toBeInTheDocument();
    expect(dialog.queryByText(UNLISTED)).not.toBeInTheDocument();
    expect(await efforts(dialog.getByLabelText('Effort'))).toEqual(AS_XHIGH);
  });

  it('follows the model of the Codex settings for a profile without its own', async () => {
    codexServer((config) => {
      config.codex = { ...config.codex, model: 'gpt-6.1', command: 'codex', extraArgs: [] };
    });
    const { element, dialog } = await profile(2);
    await loaded(combobox(element, 'Model'));
    expect(await efforts(dialog.getByLabelText('Effort'))).toEqual(['Default', 'low', 'high']);
  });

  it('offers the catalog and its efforts in the Codex settings', async () => {
    codexServer();
    const form = await open('claude');
    const model = combobox(form, 'Codex model');
    const effort = within(form).getByLabelText('Codex effort');
    expect(await offered(form, 'Codex model')).toEqual(OFFERED);

    await retype(model, 'gpt-6.1');
    expect(await efforts(effort)).toEqual(['Default', 'low', 'high']);
    expect(within(form).queryByText(UNLISTED, { exact: false })).not.toBeInTheDocument();
    await retype(model, 'gpt-9');
    expect(await efforts(effort)).toEqual(AS_XHIGH);
    expect(model).toHaveAccessibleDescription(new RegExp(UNLISTED));
  });

  it('offers the catalog and its efforts to a Codex estimator and keeps max', async () => {
    codexServer((config) => {
      const estimator = config.estimator;
      if (!estimator) throw new Error('the fixture has an estimator');
      config.estimator = { ...estimator, model: null, effort: 'max' };
    });
    const form = await open('research');
    const effort = within(form).getByLabelText('Estimator effort');

    await choose(within(form).getByLabelText('Estimator agent'), 'Codex');
    expect(effort).toHaveTextContent('max (runs as xhigh)');
    expect(await offered(form, 'Estimator model')).toEqual(OFFERED);
    await retype(combobox(form, 'Estimator model'), 'gpt-6.1');
    expect(effort).toHaveTextContent('max (not supported by the model, runs as xhigh)');
    await retype(combobox(form, 'Estimator model'), 'gpt-6.2-sol');
    expect(effort).toHaveTextContent(/^max$/);
    await retype(combobox(form, 'Estimator model'), 'gpt-9');
    expect(effort).toHaveTextContent('max (runs as xhigh)');
    expect(combobox(form, 'Estimator model')).toHaveAccessibleDescription(UNLISTED);
  });

  it('judges an estimator without its own model by the model of the Codex settings', async () => {
    codexServer((config) => {
      const estimator = config.estimator;
      if (!estimator) throw new Error('the fixture has an estimator');
      config.estimator = { ...estimator, agent: 'codex', model: null, effort: 'max' };
      config.codex = { ...config.codex, model: 'gpt-6.1', command: 'codex', extraArgs: [] };
    });
    const form = await open('research');
    const effort = within(form).getByLabelText('Estimator effort');
    await waitFor(() => {
      expect(effort).toHaveTextContent('max (not supported by the model, runs as xhigh)');
    });
    expect(await efforts(effort)).toEqual([
      'Default',
      'low',
      'high',
      'max (not supported by the model, runs as xhigh)',
    ]);
  });

  it('clears the estimator model when its agent changes, as the profile dialog does', async () => {
    const server = codexServer((config) => {
      const estimator = config.estimator;
      if (!estimator) throw new Error('the fixture has an estimator');
      config.estimator = { ...estimator, agent: 'claude', model: 'haiku', effort: 'high' };
    });
    const form = await open('research');
    const agent = within(form).getByLabelText('Estimator agent');
    const model = combobox(form, 'Estimator model');
    expect(model).toHaveValue('haiku');

    await choose(agent, 'Claude');
    expect(model).toHaveValue('haiku');
    await choose(agent, 'Codex');
    expect(model).toHaveValue('');
    expect(model).toHaveAttribute('placeholder', 'Codex setting');
    expect(model).not.toHaveAccessibleDescription(UNLISTED);
    expect(within(form).getByLabelText('Estimator effort')).toHaveTextContent('high');

    await retype(model, 'gpt-6.1');
    await choose(agent, 'Codex');
    expect(model).toHaveValue('gpt-6.1');
    await choose(agent, 'Claude');
    expect(model).toHaveValue('');
    expect(model).toHaveAttribute('placeholder', 'CLI default');
    await save(form);
    await waitFor(() => {
      expect(server.saves).toHaveLength(1);
    });
    expect(server.saves[0]?.config.estimator).toMatchObject({ agent: 'claude', model: null });
  });

  it('says that max runs as xhigh for every model that does not name it', async () => {
    codexServer(undefined, [
      ...MODELS,
      { slug: 'gpt-bare', name: 'gpt-bare', efforts: [], defaultEffort: null },
    ]);
    const { element, dialog } = await profile(2);
    const model = combobox(element, 'Model');
    const effort = dialog.getByLabelText('Effort');
    await loaded(model);
    await retype(model, 'gpt-6.2-sol');
    await choose(effort, 'max');
    expect(effort).toHaveTextContent(/^max$/);

    for (const unnamed of ['default', 'gpt-9', 'gpt-bare']) {
      await retype(model, unnamed);
      expect(effort).toHaveTextContent('max (runs as xhigh)');
    }
    expect(await efforts(effort)).toEqual(AS_XHIGH);
  });

  it('names the inherited effort in the Default choice of a Codex profile and estimator', async () => {
    codexServer((config) => {
      const estimator = config.estimator;
      if (!estimator) throw new Error('the fixture has an estimator');
      config.estimator = { ...estimator, agent: 'codex', model: null, effort: null };
      config.codex = {
        ...config.codex,
        model: 'gpt-6.1',
        effort: 'max',
        command: 'codex',
        extraArgs: [],
      };
    });
    const marked = 'Default (max, not supported by the model, runs as xhigh)';
    const codex = await profile(2);
    const effort = codex.dialog.getByLabelText('Effort');
    await waitFor(() => {
      expect(effort).toHaveTextContent(marked);
    });
    await retype(combobox(codex.element, 'Model'), 'gpt-6.2-sol');
    expect(effort).toHaveTextContent('Default (max)');
    await userEvent.click(codex.dialog.getByRole('button', { name: 'Cancel' }));
    await userEvent.click(screen.getByRole('button', { name: 'Discard' }));

    await userEvent.click(within(codex.form).getByRole('button', { name: 'Edit profile 1' }));
    const claude = within(screen.getByRole('dialog'));
    expect(claude.getByLabelText('Effort')).not.toHaveTextContent('Default (');
    await userEvent.click(claude.getByRole('button', { name: 'Cancel' }));

    const research = await open('research');
    expect(within(research).getByLabelText('Estimator effort')).toHaveTextContent(marked);
  });

  it('lists every model when the field opens on a picked one', async () => {
    codexServer();
    const form = await open('claude');
    const model = combobox(form, 'Codex model');
    expect(model).toHaveValue('default');
    const list = () => within(form).getByRole('listbox', { name: 'Codex model' });

    await userEvent.click(model);
    await waitFor(() => {
      expect(optionNames(list())).toEqual(OFFERED);
    });
    expect(within(list()).getByRole('option', { selected: true })).toHaveTextContent('default');
    await userEvent.keyboard('{Enter}');
    expect(model).toHaveValue('default');
    expect(model).toHaveAttribute('aria-expanded', 'false');
  });

  it.each([
    ['load', () => new Promise<Response>(() => undefined)],
    ['failed', () => problem(500, 'internal', 'The known values failed.')],
  ])('marks nothing about a Codex model while the known values %s', async (_state, answer) => {
    const server = codexServer((config) => {
      config.codex = {
        ...config.codex,
        model: 'gpt-9',
        effort: 'max',
        command: 'codex',
        extraArgs: [],
      };
    });
    server.api.set('GET /api/v1/known-values', answer);
    const form = await open('claude');
    const effort = within(form).getByLabelText('Codex effort');
    await userEvent.click(combobox(form, 'Codex model'));
    await userEvent.tab();

    expect(within(form).queryByText(UNLISTED, { exact: false })).not.toBeInTheDocument();
    expect(effort).toHaveTextContent(/^max$/);
    expect(await efforts(effort)).toEqual(ALL);
  });
});
