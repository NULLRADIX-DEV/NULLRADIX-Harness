import { screen, waitFor, within } from '@testing-library/react';
import { userEvent, type UserEvent } from '@testing-library/user-event';
import { beforeEach, describe, expect, it } from 'vitest';
import { json, problem } from '../../test/fakeApi';
import { renderApp } from '../../test/renderApp';
import { choose } from '../../test/select';
import { ARC_ID, at, seat, teamServer, template } from '../../test/teamServer';

// typing without a pause between keys keeps the long values fast
let user: UserEvent;

beforeEach(() => {
  user = userEvent.setup({ delay: null });
});

async function open(server: ReturnType<typeof teamServer>) {
  const view = renderApp('/settings#teams');
  await screen.findByRole('list', { name: 'Team templates' });
  return Object.assign(server, { router: view.router });
}

function defaults() {
  return [
    template('default', { isDefault: true }),
    template('fast', { maxRounds: 2, budgetCents: 1250, budgetTokens: 2_000_000 }),
  ];
}

async function dialog(button: string, title = button) {
  await user.click(await screen.findByRole('button', { name: button }));
  const role = button.startsWith('Delete ') ? 'alertdialog' : 'dialog';
  return within(await screen.findByRole(role, { name: title }));
}

async function inProject() {
  await choose(await screen.findByRole('combobox', { name: 'Scope' }), 'ARC - Arches');
  await screen.findByRole('list', { name: 'Team templates of ARC' });
}

describe('TeamsSection list', () => {
  it('shows the templates of the global scope with default, rounds, budget and members', async () => {
    await open(teamServer(defaults()));
    const list = screen.getByRole('list', { name: 'Team templates' });
    const rows = within(list).getAllByRole('listitem');
    expect(rows).toHaveLength(2);
    expect(within(at(rows, 0)).getByText('default')).toBeInTheDocument();
    expect(within(at(rows, 0)).getByText('Default')).toBeInTheDocument();
    expect(within(at(rows, 0)).getByText('3 rounds')).toBeInTheDocument();
    expect(within(at(rows, 0)).getByText('No budget')).toBeInTheDocument();
    expect(
      within(at(rows, 0)).getByText('2 builders, reviewers correctness and security'),
    ).toBeInTheDocument();
    expect(within(at(rows, 1)).queryByText('Default')).not.toBeInTheDocument();
    expect(within(at(rows, 1)).getByText('2 rounds')).toBeInTheDocument();
    expect(within(at(rows, 1)).getByText('Budget $12.50, 2M tokens')).toBeInTheDocument();
  });

  it('shows project templates over global ones and says what shadows what', async () => {
    const global = template('shared', { isDefault: true });
    const own = template('shared', { projectId: ARC_ID });
    const other = template('only-arc', { projectId: ARC_ID, isDefault: true });
    await open(teamServer([global, own, other]));
    await inProject();

    const list = screen.getByRole('list', { name: 'Team templates of ARC' });
    const rows = within(list).getAllByRole('listitem');
    expect(rows.map((row) => within(row).getByRole('strong').textContent)).toEqual([
      'shared',
      'only-arc',
      'shared',
    ]);
    expect(within(at(rows, 0)).getByText('Shadows the global template')).toBeVisible();
    // only the default of the project is just Default
    expect(within(list).getAllByText('Default')).toHaveLength(1);
    expect(within(at(rows, 1)).getByText('Default')).toBeVisible();
    expect(within(at(rows, 2)).getByText('Global default')).toBeVisible();
    expect(within(at(rows, 2)).getByText('Shadowed by a project template')).toBeVisible();
    // a global template is changed in the global scope
    expect(within(at(rows, 2)).queryByRole('button')).not.toBeInTheDocument();
    expect(within(at(rows, 0)).getByRole('button', { name: 'Edit shared' })).toBeVisible();
  });

  it('marks a template teams cannot use with the reason', async () => {
    const broken = template('broken', {
      problem: 'the profile of the builder slot 0 was deleted',
      members: [
        seat('orchestrator', 0),
        seat('builder', 0, { profile: 'gone-profile', profileGone: true }),
        seat('reviewer', 0, { focus: 'correctness' }),
      ],
    });
    await open(teamServer([template('default', { isDefault: true }), broken]));
    const row = screen.getByText('broken').closest('li') as HTMLElement;
    expect(within(row).getByText('Cannot be used')).toBeVisible();
    expect(within(row).getByText('the profile of the builder slot 0 was deleted')).toBeVisible();

    await user.click(within(row).getByRole('button', { name: 'Edit broken' }));
    const form = within(screen.getByRole('dialog', { name: 'Edit broken' }));
    expect(form.getByRole('combobox', { name: 'Builder 1 profile' })).toHaveTextContent(
      '(missing: gone-profile)',
    );
    expect(await form.findByText('No profile is named gone-profile. Pick another.')).toBeVisible();
    expect(form.getByRole('button', { name: 'Save' })).toBeDisabled();
  });
});

describe('TeamsSection repair', () => {
  it('saves the seats again when the deleted profile is back under its name', async () => {
    // the profile medium was deleted and made again: the list still flags the seat
    const broken = template('broken', {
      problem: 'the profile of the orchestrator was deleted',
      members: [
        seat('orchestrator', 0, { profile: 'medium', profileGone: true }),
        seat('builder', 0),
        seat('reviewer', 0, { focus: 'correctness' }),
      ],
    });
    const server = await open(teamServer([template('default', { isDefault: true }), broken]));
    const form = await dialog('Edit broken');
    // nothing changed, yet the save is open because it repairs the template
    await user.click(form.getByRole('button', { name: 'Save' }));
    await waitFor(() => {
      expect(server.patches).toHaveLength(1);
    });
    expect(server.patches[0]?.body.members).toEqual([
      { role: 'orchestrator', slot: 0, profile: 'medium', profileGone: false },
      { role: 'builder', slot: 0, profileGone: false },
      { role: 'reviewer', slot: 0, focus: 'correctness', profileGone: false },
    ]);
  });
});

describe('TeamsSection switch', () => {
  it('sets the global switch with the version read', async () => {
    const server = await open(teamServer(defaults()));
    const toggle = await screen.findByRole('switch', { name: 'Team by default' });
    await waitFor(() => {
      expect(toggle).toBeEnabled();
    });
    expect(toggle).not.toBeChecked();
    await user.click(toggle);
    await waitFor(() => {
      expect(server.puts).toEqual([{ byDefault: true, version: 0, projectId: null }]);
    });
    await waitFor(() => {
      expect(screen.getByRole('switch', { name: 'Team by default' })).toBeChecked();
    });
  });

  it('names the default template in the hint', async () => {
    await open(teamServer(defaults()));
    expect(
      await screen.findByText(
        /Every ticket without the label team:single gets a team with the template default\. Tickets run with one agent when the default template cannot be used\./,
      ),
    ).toBeVisible();
  });

  it('lets a project inherit, switch on or off and shows what it gets', async () => {
    const server = await open(
      teamServer(defaults(), { globalSwitch: { byDefault: true, version: 2 } }),
    );
    await inProject();
    const group = await screen.findByRole('radiogroup', { name: 'Team by default' });
    await waitFor(() => {
      expect(within(group).getByRole('radio', { name: 'Inherit' })).toBeEnabled();
    });
    expect(within(group).getByRole('radio', { name: 'Inherit' })).toBeChecked();
    expect(
      screen.getByText(/Tickets of ARC get a team with the template default unless/),
    ).toBeVisible();
    expect(screen.getByText(/Inherit follows the global switch, which is on\./)).toBeVisible();

    await user.click(within(group).getByRole('radio', { name: 'Off' }));
    await waitFor(() => {
      expect(server.puts.at(-1)).toEqual({ projectId: ARC_ID, byDefault: false, version: 0 });
    });
    expect(await screen.findByText(/Tickets of ARC get one agent unless a label/)).toBeVisible();
    await waitFor(() => {
      expect(within(group).getByRole('radio', { name: 'Off' })).toBeChecked();
    });

    await user.click(within(group).getByRole('radio', { name: 'Inherit' }));
    await waitFor(() => {
      expect(server.puts.at(-1)).toEqual({ projectId: ARC_ID, byDefault: null, version: 1 });
    });
    await waitFor(() => {
      expect(within(group).getByRole('radio', { name: 'Inherit' })).toBeChecked();
    });
  });

  it('says the setting changed meanwhile and shows the current value', async () => {
    const server = await open(teamServer(defaults()));
    const toggle = await screen.findByRole('switch', { name: 'Team by default' });
    await waitFor(() => {
      expect(toggle).toBeEnabled();
    });
    // another client turned it on after the page read version 0
    server.setSwitch(null, true, 4);
    await user.click(toggle);
    expect(await screen.findByText('Changed meanwhile. The current value is shown.')).toBeVisible();
    await waitFor(() => {
      expect(screen.getByRole('switch', { name: 'Team by default' })).toBeChecked();
    });
  });
});

describe('TeamsSection create', () => {
  it('adds a template with seats, a budget and the default flag', async () => {
    const server = await open(teamServer(defaults()));
    const form = await dialog('New team template');
    await user.type(form.getByRole('textbox', { name: 'Name' }), 'big-team');
    await choose(form.getByRole('combobox', { name: 'Max rounds' }), '4');
    await user.type(form.getByRole('textbox', { name: 'Budget in dollars' }), '50');
    await user.type(form.getByRole('textbox', { name: 'Budget in tokens' }), '3,000,000');
    await choose(form.getByRole('combobox', { name: 'Orchestrator profile' }), 'large');
    await choose(form.getByRole('combobox', { name: 'Builder 2 profile' }), 'small');
    await user.click(form.getByRole('button', { name: 'Add builder' }));
    await user.type(form.getByRole('textbox', { name: 'Builder 3 prompt' }), 'Build it with care');
    await user.click(form.getByRole('button', { name: 'Remove reviewer 2' }));
    await user.click(form.getByRole('switch', { name: 'Default of this scope' }));
    await user.click(form.getByRole('button', { name: 'Add template' }));

    await waitFor(() => {
      expect(server.created).toHaveLength(1);
    });
    expect(server.created[0]).toEqual({
      name: 'big-team',
      isDefault: true,
      maxRounds: 4,
      budgetCents: 5000,
      budgetTokens: 3_000_000,
      members: [
        { role: 'orchestrator', slot: 0, profile: 'large', profileGone: false },
        { role: 'builder', slot: 0, profileGone: false },
        { role: 'builder', slot: 1, profile: 'small', profileGone: false },
        { role: 'builder', slot: 2, prompt: 'Build it with care', profileGone: false },
        { role: 'reviewer', slot: 0, focus: 'correctness', profileGone: false },
      ],
    });
    // the former default stops being it
    const list = screen.getByRole('list', { name: 'Team templates' });
    await waitFor(() => {
      expect(within(list).getAllByText('Default')).toHaveLength(1);
    });
    const row = within(list).getByText('big-team').closest('li') as HTMLElement;
    expect(within(row).getByText('Default')).toBeVisible();
    expect(within(row).getByText('4 rounds')).toBeVisible();
  });

  it('closes after a save that the person typed into while it ran', async () => {
    const server = await open(teamServer(defaults()));
    const release = server.holdNextCreate();
    const form = await dialog('New team template');
    const name = form.getByRole('textbox', { name: 'Name' });
    await user.type(name, 'slow-team');
    await user.click(form.getByRole('button', { name: 'Add template' }));
    await waitFor(() => {
      expect(server.created).toHaveLength(1);
    });
    await user.type(form.getByRole('textbox', { name: 'Budget in dollars' }), '5');
    release();
    await waitFor(() => {
      expect(screen.queryByRole('dialog', { name: 'New team template' })).toBeNull();
    });
    expect(server.created).toHaveLength(1);
    expect(server.rows().filter((row) => row.name === 'slow-team')).toHaveLength(1);
  });

  it('creates a template of the chosen project', async () => {
    const server = await open(teamServer(defaults()));
    await inProject();
    const form = await dialog('New team template');
    await user.type(form.getByRole('textbox', { name: 'Name' }), 'arc-team');
    await user.click(form.getByRole('button', { name: 'Add template' }));
    await waitFor(() => {
      expect(server.created[0]?.projectId).toBe(ARC_ID);
    });
  });

  it('checks the name, the budget and a custom reviewer before sending', async () => {
    const server = await open(teamServer(defaults()));
    const form = await dialog('New team template');
    const submit = form.getByRole('button', { name: 'Add template' });
    const name = form.getByRole('textbox', { name: 'Name' });
    expect(submit).toBeDisabled();

    await user.type(name, 'Big Team');
    expect(form.getByText('Use 1 to 40 characters from a-z, 0-9 and -.')).toBeVisible();
    expect(submit).toBeDisabled();
    await user.clear(name);
    await user.type(name, 'single');
    expect(form.getByText('single is taken by the label team:single.')).toBeVisible();
    await user.clear(name);
    await user.type(name, 'fast');
    expect(form.getByText('This scope already has a template with this name.')).toBeVisible();
    await user.clear(name);
    await user.type(name, 'ok-name');
    expect(submit).toBeEnabled();

    await user.type(form.getByRole('textbox', { name: 'Budget in dollars' }), '0');
    expect(form.getByText('Use 0.01 to 100000 dollars, or leave it empty.')).toBeVisible();
    expect(submit).toBeDisabled();
    await user.clear(form.getByRole('textbox', { name: 'Budget in dollars' }));
    expect(submit).toBeEnabled();

    await choose(form.getByRole('combobox', { name: 'Reviewer 1 focus' }), 'Custom');
    expect(form.getByText('A custom reviewer needs a prompt.')).toBeVisible();
    expect(submit).toBeDisabled();
    await user.type(form.getByRole('textbox', { name: 'Reviewer 1 prompt' }), 'Check docs');
    expect(submit).toBeEnabled();
    expect(server.created).toHaveLength(0);
  });

  it('keeps one to four builders and up to three reviewers', async () => {
    await open(teamServer(defaults()));
    const form = await dialog('New team template');
    const addBuilder = form.getByRole('button', { name: 'Add builder' });
    await user.click(addBuilder);
    await user.click(addBuilder);
    expect(addBuilder).toBeDisabled();
    expect(form.getByRole('group', { name: 'Builder 4' })).toBeVisible();
    for (const number of [4, 3, 2]) {
      await user.click(form.getByRole('button', { name: `Remove builder ${String(number)}` }));
    }
    expect(form.queryByRole('button', { name: /Remove builder/ })).not.toBeInTheDocument();

    const addReviewer = form.getByRole('button', { name: 'Add reviewer' });
    await user.click(addReviewer);
    expect(addReviewer).toBeDisabled();
    expect(form.getByRole('combobox', { name: 'Reviewer 3 focus' })).toHaveTextContent('Custom');
  });

  it('puts the field problems of the daemon under the field', async () => {
    const server = await open(teamServer(defaults()));
    const form = await dialog('New team template');
    await user.type(form.getByRole('textbox', { name: 'Name' }), 'checked');
    await user.type(form.getByRole('textbox', { name: 'Builder 2 prompt' }), 'Build it');
    server.refuseNext(() =>
      problem(422, 'team-template-invalid', 'invalid', [
        { field: 'members[2].prompt', message: 'uses unknown placeholders {{nope}}' },
      ]),
    );
    await user.click(form.getByRole('button', { name: 'Add template' }));
    const message = await form.findByText('uses unknown placeholders {{nope}}');
    expect(form.getByRole('textbox', { name: 'Builder 2 prompt' })).toHaveAccessibleDescription(
      'uses unknown placeholders {{nope}}',
    );
    expect(message).toBeVisible();
    expect(form.queryByText(/Could not save/)).not.toBeInTheDocument();
    // the answer belongs to what was sent: removing a seat must not move it to another
    await user.click(form.getByRole('button', { name: 'Remove builder 1' }));
    expect(form.queryByText('uses unknown placeholders {{nope}}')).not.toBeInTheDocument();
  });

  it('puts a refused number of rounds at the select', async () => {
    const server = await open(teamServer(defaults()));
    const form = await dialog('New team template');
    await user.type(form.getByRole('textbox', { name: 'Name' }), 'rounds');
    server.refuseNext(() =>
      problem(422, 'team-template-invalid', 'invalid', [
        { field: 'maxRounds', message: 'Use 1 to 5 rounds.' },
      ]),
    );
    await user.click(form.getByRole('button', { name: 'Add template' }));
    await form.findByText('Use 1 to 5 rounds.');
    expect(form.getByRole('combobox', { name: 'Max rounds' })).toHaveAccessibleDescription(
      'Use 1 to 5 rounds.',
    );
  });

  it('says a taken name at the name field', async () => {
    const server = await open(teamServer(defaults()));
    const form = await dialog('New team template');
    await user.type(form.getByRole('textbox', { name: 'Name' }), 'fresh');
    server.refuseNext(() => problem(409, 'team-template-name-taken', 'taken'));
    await user.click(form.getByRole('button', { name: 'Add template' }));
    expect(
      await form.findByText('This scope already has a template with this name.'),
    ).toBeVisible();
    expect(form.getByRole('textbox', { name: 'Name' })).toHaveAccessibleDescription(
      'This scope already has a template with this name.',
    );
    // typing takes the answer back, it was about the old name
    await user.type(form.getByRole('textbox', { name: 'Name' }), '2');
    expect(
      form.queryByText('This scope already has a template with this name.'),
    ).not.toBeInTheDocument();
  });

  it('says the limit of 50 and keeps the dialog open', async () => {
    const server = await open(teamServer(defaults()));
    const form = await dialog('New team template');
    await user.type(form.getByRole('textbox', { name: 'Name' }), 'one-more');
    server.refuseNext(() => problem(422, 'team-template-limit', 'limit'));
    await user.click(form.getByRole('button', { name: 'Add template' }));
    expect(
      await form.findByText('A scope holds at most 50 templates. Delete one first.'),
    ).toBeVisible();
    expect(screen.getByRole('dialog', { name: 'New team template' })).toBeVisible();
  });

  it('keeps the new button off at 50 templates and says why', async () => {
    const many = Array.from({ length: 50 }, (_, at) => template(`t-${String(at)}`));
    await open(teamServer([template('default', { isDefault: true }), ...many.slice(1)]));
    const button = screen.getByRole('button', {
      name: 'New team template. At most 50 templates per scope.',
    });
    expect(button).toHaveAttribute('aria-disabled', 'true');
    await user.click(button);
    expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
  });

  it('says only a person changes templates', async () => {
    const server = await open(teamServer(defaults()));
    const form = await dialog('New team template');
    await user.type(form.getByRole('textbox', { name: 'Name' }), 'mine');
    server.refuseNext(() => problem(403, 'decision-needs-person', 'person'));
    await user.click(form.getByRole('button', { name: 'Add template' }));
    expect(await form.findByText('Only a person can change team templates.')).toBeVisible();
  });
});

describe('TeamsSection edit', () => {
  it('sends only what changed', async () => {
    const fast = at(defaults(), 1);
    const server = await open(teamServer([at(defaults(), 0), fast]));
    const form = await dialog('Edit fast');
    expect(form.getByRole('button', { name: 'Save' })).toBeDisabled();
    await choose(form.getByRole('combobox', { name: 'Max rounds' }), '5');
    await user.clear(form.getByRole('textbox', { name: 'Budget in dollars' }));
    await user.click(form.getByRole('button', { name: 'Save' }));

    await waitFor(() => {
      expect(server.patches).toHaveLength(1);
    });
    expect(server.patches[0]).toEqual({
      id: fast.id,
      body: { version: 1, maxRounds: 5, budgetCents: null },
    });
    await waitFor(() => {
      expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
    });
    const row = screen.getByText('fast').closest('li') as HTMLElement;
    expect(within(row).getByText('5 rounds')).toBeVisible();
    expect(within(row).getByText('Budget 2M tokens')).toBeVisible();
  });

  it('replaces the seats when one changes and counts slots from zero', async () => {
    const fast = template('fast');
    const server = await open(teamServer([template('default', { isDefault: true }), fast]));
    const form = await dialog('Edit fast');
    await user.click(form.getByRole('button', { name: 'Remove builder 1' }));
    await choose(form.getByRole('combobox', { name: 'Reviewer 2 focus' }), 'Correctness');
    await user.click(form.getByRole('button', { name: 'Save' }));
    await waitFor(() => {
      expect(server.patches).toHaveLength(1);
    });
    expect(server.patches[0]?.body.members).toEqual([
      { role: 'orchestrator', slot: 0, profile: 'medium', profileGone: false },
      { role: 'builder', slot: 0, profileGone: false },
      { role: 'reviewer', slot: 0, focus: 'correctness', profile: 'medium', profileGone: false },
      { role: 'reviewer', slot: 1, focus: 'correctness', profile: 'medium', profileGone: false },
    ]);
  });

  it('moves the default of the scope to the edited template', async () => {
    const fast = template('fast');
    const server = await open(teamServer([template('default', { isDefault: true }), fast]));
    const form = await dialog('Edit fast');
    await user.click(form.getByRole('switch', { name: 'Default of this scope' }));
    await user.click(form.getByRole('button', { name: 'Save' }));
    await waitFor(() => {
      expect(server.patches[0]?.body).toEqual({ version: 1, isDefault: true });
    });
    const list = screen.getByRole('list', { name: 'Team templates' });
    await waitFor(() => {
      const row = within(list).getByText('fast').closest('li') as HTMLElement;
      expect(within(row).getByText('Default')).toBeVisible();
    });
    const old = within(list).getByText('default').closest('li') as HTMLElement;
    expect(within(old).queryByText('Default')).not.toBeInTheDocument();
  });

  it('keeps the global default as it is and says how to move it', async () => {
    await open(teamServer(defaults()));
    const form = await dialog('Edit default');
    expect(form.getByRole('switch', { name: 'Default of this scope' })).toBeDisabled();
    expect(form.getByText('Make another template the default to change this one.')).toBeVisible();
  });

  it('offers Load current after a conflict and saves again on the newer version', async () => {
    const fast = template('fast');
    const server = await open(teamServer([template('default', { isDefault: true }), fast]));
    const form = await dialog('Edit fast');
    await choose(form.getByRole('combobox', { name: 'Max rounds' }), '4');
    // another client saved first
    server.change(fast.id, { maxRounds: 2 });
    await user.click(form.getByRole('button', { name: 'Save' }));

    const conflict = await screen.findByRole('alertdialog', { name: 'Save conflict' });
    expect(within(conflict).getByText('Changed meanwhile.')).toBeVisible();
    const load = within(conflict).getByRole('button', { name: 'Load current' });
    await waitFor(() => {
      expect(load).toBeEnabled();
    });
    await user.click(load);
    await waitFor(() => {
      expect(form.getByRole('combobox', { name: 'Max rounds' })).toHaveTextContent('2');
    });
    expect(screen.queryByRole('alertdialog', { name: 'Save conflict' })).not.toBeInTheDocument();
  });

  it('keeps my change on the newer version after a conflict', async () => {
    const fast = template('fast');
    const server = await open(teamServer([template('default', { isDefault: true }), fast]));
    const form = await dialog('Edit fast');
    await choose(form.getByRole('combobox', { name: 'Max rounds' }), '4');
    server.change(fast.id, { budgetCents: 700 });
    await user.click(form.getByRole('button', { name: 'Save' }));
    const conflict = await screen.findByRole('alertdialog', { name: 'Save conflict' });
    const keep = within(conflict).getByRole('button', { name: 'Keep mine' });
    await waitFor(() => {
      expect(keep).toBeEnabled();
    });
    await user.click(keep);
    await waitFor(() => {
      expect(server.patches).toHaveLength(2);
    });
    expect(server.patches[1]?.body).toEqual({ version: 2, maxRounds: 4 });
    expect(server.rows().find((row) => row.id === fast.id)).toMatchObject({
      maxRounds: 4,
      budgetCents: 700,
    });
  });
});

describe('TeamsSection delete', () => {
  it('asks, then deletes with the version of the template', async () => {
    const fast = template('fast', { version: 3 });
    const server = await open(teamServer([template('default', { isDefault: true }), fast]));
    const form = await dialog('Delete fast');
    expect(
      form.getByText('Teams that already run keep their own copy of the template.'),
    ).toBeVisible();
    await user.click(form.getByRole('button', { name: 'Delete' }));
    await waitFor(() => {
      expect(server.deletes).toEqual([{ id: fast.id, version: 3 }]);
    });
    await waitFor(() => {
      expect(screen.queryByText('fast')).not.toBeInTheDocument();
    });
  });

  it('keeps Delete off for the global default and says why', async () => {
    const server = await open(teamServer(defaults()));
    const button = screen.getByRole('button', {
      name: 'Delete default. The global default stays; make another template the default first.',
    });
    expect(button).toHaveAttribute('aria-disabled', 'true');
    await user.click(button);
    expect(screen.queryByRole('alertdialog')).not.toBeInTheDocument();
    expect(server.deletes).toEqual([]);
  });

  it('says the daemon refuses to drop the last default', async () => {
    const server = await open(teamServer(defaults()));
    const form = await dialog('Delete fast');
    server.refuseNext(() => problem(409, 'team-template-last-default', 'last'));
    await user.click(form.getByRole('button', { name: 'Delete' }));
    expect(
      await form.findByText(
        'The global default cannot be deleted or dropped. Make another template the default first.',
      ),
    ).toBeVisible();
    expect(server.rows()).toHaveLength(2);
  });

  it('offers Load current when the template changed meanwhile', async () => {
    const fast = template('fast');
    const server = await open(teamServer([template('default', { isDefault: true }), fast]));
    const form = await dialog('Delete fast');
    server.change(fast.id, { maxRounds: 2 });
    await user.click(form.getByRole('button', { name: 'Delete' }));
    const conflict = await screen.findByRole('alertdialog', { name: 'Delete conflict' });
    const load = within(conflict).getByRole('button', { name: 'Load current' });
    await waitFor(() => {
      expect(load).toBeEnabled();
    });
    await user.click(load);
    await waitFor(() => {
      expect(screen.queryByRole('alertdialog')).not.toBeInTheDocument();
    });
    expect(server.rows()).toHaveLength(2);
    const row = screen.getByText('fast').closest('li') as HTMLElement;
    await waitFor(() => {
      expect(within(row).getByText('2 rounds')).toBeVisible();
    });
  });

  it('says a template that is gone', async () => {
    const fast = template('fast');
    const server = await open(teamServer([template('default', { isDefault: true }), fast]));
    const form = await dialog('Delete fast');
    server.refuseNext(() => problem(404, 'team-template-not-found', 'gone'));
    await user.click(form.getByRole('button', { name: 'Delete' }));
    expect(await form.findByText('This template no longer exists.')).toBeVisible();
  });
});

describe('TeamsSection unsaved edits', () => {
  const nav = () => screen.getByRole('navigation', { name: 'Settings sections' });
  const question = () => screen.queryByRole('alertdialog', { name: 'Leave without saving?' });

  it('asks before the section changes while a new template has input', async () => {
    const { router } = await open(teamServer(defaults()));
    const form = await dialog('New team template');
    await user.type(form.getByRole('textbox', { name: 'Name' }), 'draft');
    await user.click(within(nav()).getByRole('link', { name: 'Security' }));
    expect(question()).not.toBeNull();
    await user.click(screen.getByRole('button', { name: 'Stay' }));
    expect(router.state.location.hash).toBe('#teams');
    await user.click(within(nav()).getByRole('link', { name: 'Security' }));
    await user.click(screen.getByRole('button', { name: 'Leave' }));
    expect(router.state.location.hash).toBe('#security');
  });

  it('asks while an edit of a template is not saved', async () => {
    await open(teamServer(defaults()));
    const form = await dialog('Edit fast');
    await choose(form.getByRole('combobox', { name: 'Max rounds' }), '5');
    await user.click(within(nav()).getByRole('link', { name: 'Security' }));
    expect(question()).not.toBeNull();
  });

  it('does not ask for a form without input', async () => {
    await open(teamServer(defaults()));
    await dialog('New team template');
    await user.click(within(nav()).getByRole('link', { name: 'Security' }));
    expect(question()).toBeNull();
  });
});

describe('TeamsSection loading', () => {
  it('shows an error with Try again when the templates do not load', async () => {
    teamServer(defaults()).api.set('GET /api/v1/team-templates', () => json(500, { error: 'x' }));
    renderApp('/settings#teams');
    expect(await screen.findByText('Could not load the team templates.')).toBeVisible();
    expect(screen.getByRole('button', { name: 'Try again' })).toBeVisible();
  });
});
