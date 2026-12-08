import { screen, waitFor, within } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { describe, expect, it } from 'vitest';
import { fakeApi, json, problem } from '../../test/fakeApi';
import { renderApp } from '../../test/renderApp';
import { choose } from '../../test/select';
import type { Project } from '../projects/queries';
import type { TicketTemplate } from './queries';

const ARC_ID = '0190a0b0-0000-7000-8000-000000000001';
const BEX_ID = '0190a0b0-0000-7000-8000-000000000002';
const ROUTE = (id: string) => `/api/v1/projects/${id}/ticket-templates`;

function project(id: string, key: string, name: string): Project {
  return { id, key, name, createdAt: 1, updatedAt: 1, version: 1 };
}

function template(name: string, overrides: Partial<TicketTemplate> = {}): TicketTemplate {
  return {
    name,
    description: `${name} description`,
    acceptance: `${name} acceptance`,
    labels: [name.toLowerCase()],
    priority: null,
    ...overrides,
  };
}

const BUG = template('Bug', { priority: 'high' });
const FEATURE = template('Feature');
const REFACTOR = template('Refactor');
const BUILTINS = [BUG, FEATURE, REFACTOR];

interface Saved {
  items: TicketTemplate[];
  version: number;
}

// In-memory daemon of the template routes of the project ARC.
function templatesServer(initial: Saved = { items: BUILTINS, version: 0 }, projects = [ARC_ID]) {
  let state = initial;
  const api = fakeApi({
    'GET /api/v1/projects': () =>
      json(200, {
        items: [project(ARC_ID, 'ARC', 'Arches'), project(BEX_ID, 'BEX', 'Bexley')].filter((each) =>
          projects.includes(each.id),
        ),
      }),
    'GET /api/v1/boards': () => json(200, { items: [] }),
    [`GET ${ROUTE(ARC_ID)}`]: () => json(200, state),
    [`PUT ${ROUTE(ARC_ID)}`]: async (request) => {
      const body = (await request.json()) as { version: number; items: TicketTemplate[] };
      if (body.version !== state.version) return problem(409, 'version-conflict', 'stale');
      state = { items: body.items, version: state.version + 1 };
      return json(200, state);
    },
    [`DELETE ${ROUTE(ARC_ID)}`]: (request) => {
      const version = Number(new URL(request.url).searchParams.get('version'));
      if (version !== state.version) return problem(409, 'version-conflict', 'stale');
      state = { items: BUILTINS, version: state.version + 1 };
      return new Response(null, { status: 204 });
    },
    [`GET ${ROUTE(BEX_ID)}`]: () => json(200, { items: [FEATURE], version: 3 }),
  });
  return { api, state: () => state };
}

async function open(server = templatesServer()) {
  renderApp('/settings#ticket-templates');
  const list = await screen.findByRole('list', { name: 'Templates of ARC' });
  return { ...server, list };
}

async function lastPut(api: ReturnType<typeof fakeApi>, index = -1) {
  await waitFor(() => {
    expect(api.requests(`PUT ${ROUTE(ARC_ID)}`).length).toBeGreaterThan(0);
  });
  const requests = api.requests(`PUT ${ROUTE(ARC_ID)}`);
  const request = requests.at(index);
  return (await request?.clone().json()) as { version: number; items: TicketTemplate[] };
}

function names(items: TicketTemplate[]) {
  return items.map((item) => item.name);
}

const SAVED: Saved = { items: BUILTINS, version: 1 };

describe('TemplatesSection', () => {
  it('shows the built-in templates with the muted line and saves an edit with version 0', async () => {
    const { api, list } = await open();
    expect(
      screen.getByText('Built-in templates; your first change saves them for this project.'),
    ).toBeInTheDocument();
    expect(within(list).getByText('Bug')).toBeInTheDocument();
    expect(within(list).getByText('High')).toBeInTheDocument();
    expect(within(list).getByText('refactor')).toBeInTheDocument();

    await userEvent.click(screen.getByRole('button', { name: 'Edit Feature' }));
    const form = within(screen.getByRole('dialog', { name: 'Edit Feature' }));
    await userEvent.type(form.getByRole('textbox', { name: 'Acceptance' }), ' more');
    await userEvent.click(form.getByRole('button', { name: 'Save' }));

    const body = await lastPut(api);
    expect(body.version).toBe(0);
    expect(names(body.items)).toEqual(['Bug', 'Feature', 'Refactor']);
    expect(body.items[1]?.acceptance).toBe('Feature acceptance more');
    await waitFor(() => {
      expect(
        screen.queryByText('Built-in templates; your first change saves them for this project.'),
      ).not.toBeInTheDocument();
    });
  });

  it('adds a template at the end', async () => {
    const { api } = await open(templatesServer(SAVED));
    await userEvent.click(screen.getByRole('button', { name: 'New template' }));
    const form = within(screen.getByRole('dialog', { name: 'New template' }));
    await userEvent.type(form.getByRole('textbox', { name: 'Name' }), '  Docs ');
    await choose(form.getByRole('combobox', { name: 'Priority' }), 'Low');
    await userEvent.type(form.getByRole('combobox', { name: 'Labels' }), 'docs, writing');
    await userEvent.type(form.getByRole('textbox', { name: 'Description' }), 'Write it');
    await userEvent.type(form.getByRole('textbox', { name: 'Acceptance' }), 'Read it');
    await userEvent.click(form.getByRole('button', { name: 'Add template' }));

    const body = await lastPut(api);
    expect(body.version).toBe(1);
    expect(body.items).toEqual([
      ...BUILTINS,
      {
        name: 'Docs',
        description: 'Write it',
        acceptance: 'Read it',
        labels: ['docs', 'writing'],
        priority: 'low',
      },
    ]);
    expect(await screen.findByText('writing')).toBeInTheDocument();
  });

  it('edits a template in place', async () => {
    const { api } = await open(templatesServer(SAVED));
    await userEvent.click(screen.getByRole('button', { name: 'Edit Feature' }));
    const form = within(screen.getByRole('dialog', { name: 'Edit Feature' }));
    const name = form.getByRole('textbox', { name: 'Name' });
    await userEvent.clear(name);
    await userEvent.type(name, 'Story');
    await userEvent.click(form.getByRole('button', { name: 'Save' }));

    const body = await lastPut(api);
    expect(body.version).toBe(1);
    expect(names(body.items)).toEqual(['Bug', 'Story', 'Refactor']);
  });

  it('moves a template up and down and disables the ends', async () => {
    const { api, list } = await open(templatesServer(SAVED));
    expect(within(list).getByRole('button', { name: 'Move Bug up' })).toBeDisabled();
    expect(within(list).getByRole('button', { name: 'Move Refactor down' })).toBeDisabled();

    await userEvent.click(within(list).getByRole('button', { name: 'Move Feature up' }));
    expect(names((await lastPut(api)).items)).toEqual(['Feature', 'Bug', 'Refactor']);

    await waitFor(() => {
      expect(within(list).getByRole('button', { name: 'Move Bug down' })).toBeEnabled();
    });
    await userEvent.click(within(list).getByRole('button', { name: 'Move Bug down' }));
    await waitFor(() => {
      expect(api.requests(`PUT ${ROUTE(ARC_ID)}`)).toHaveLength(2);
    });
    const body = await lastPut(api);
    expect(body.version).toBe(2);
    expect(names(body.items)).toEqual(['Feature', 'Refactor', 'Bug']);
  });

  it('deletes at once and Undo puts it back at its old index with the newer version', async () => {
    const { api, state } = await open(templatesServer(SAVED));
    await userEvent.click(screen.getByRole('button', { name: 'Delete Feature' }));
    expect(names((await lastPut(api)).items)).toEqual(['Bug', 'Refactor']);
    expect(await screen.findByText('Feature deleted')).toBeInTheDocument();
    await waitFor(() => {
      expect(screen.queryByRole('button', { name: 'Edit Feature' })).not.toBeInTheDocument();
    });

    await userEvent.click(screen.getByRole('button', { name: 'Undo' }));
    await waitFor(() => {
      expect(api.requests(`PUT ${ROUTE(ARC_ID)}`)).toHaveLength(2);
    });
    const body = await lastPut(api);
    expect(body.version).toBe(2);
    expect(body.items).toEqual(BUILTINS);
    expect(state().version).toBe(3);
  });

  it('shows a name problem of the edited index at the Name field', async () => {
    const { api } = await open(templatesServer(SAVED));
    api.set(`PUT ${ROUTE(ARC_ID)}`, () =>
      problem(422, 'ticket-templates-invalid', 'invalid', [
        { field: 'items[1].name', message: 'Another template has this name.' },
        { field: 'items[0].name', message: 'Not this one.' },
      ]),
    );
    await userEvent.click(screen.getByRole('button', { name: 'Edit Feature' }));
    const form = within(screen.getByRole('dialog', { name: 'Edit Feature' }));
    await userEvent.type(form.getByRole('textbox', { name: 'Name' }), '2');
    await userEvent.click(form.getByRole('button', { name: 'Save' }));

    const message = await form.findByText('Another template has this name.');
    expect(form.getByRole('textbox', { name: 'Name' })).toHaveAttribute('aria-invalid', 'true');
    expect(form.getByRole('textbox', { name: 'Name' })).toHaveAccessibleDescription(
      'Another template has this name.',
    );
    expect(message).toBeInTheDocument();
    expect(form.getByRole('alert')).toHaveTextContent('invalid');
  });

  it('shows the detail of a refused save in the dialog', async () => {
    const { api } = await open(templatesServer(SAVED));
    api.set(`PUT ${ROUTE(ARC_ID)}`, () =>
      problem(403, 'decision-needs-person', 'changing ticket templates needs a person'),
    );
    await userEvent.click(screen.getByRole('button', { name: 'Edit Bug' }));
    const form = within(screen.getByRole('dialog', { name: 'Edit Bug' }));
    await userEvent.type(form.getByRole('textbox', { name: 'Description' }), '!');
    await userEvent.click(form.getByRole('button', { name: 'Save' }));
    expect(await form.findByRole('alert')).toHaveTextContent(
      'changing ticket templates needs a person',
    );
  });

  it('offers Load current after a 409 and refetches then', async () => {
    const { api } = await open(templatesServer(SAVED));
    api.set(`PUT ${ROUTE(ARC_ID)}`, () => problem(409, 'version-conflict', 'stale'));
    await userEvent.click(screen.getByRole('button', { name: 'Delete Bug' }));

    expect(await screen.findByText('Changed meanwhile.')).toBeInTheDocument();
    // the failed save refetches on its own; wait for that before counting
    await waitFor(() => {
      expect(api.requests(`GET ${ROUTE(ARC_ID)}`)).toHaveLength(2);
    });
    expect(api.requests(`PUT ${ROUTE(ARC_ID)}`)).toHaveLength(1);

    await userEvent.click(screen.getByRole('button', { name: 'Load current' }));
    await waitFor(() => {
      expect(api.requests(`GET ${ROUTE(ARC_ID)}`)).toHaveLength(3);
    });
    expect(screen.queryByText('Changed meanwhile.')).not.toBeInTheDocument();
    expect(api.requests(`PUT ${ROUTE(ARC_ID)}`)).toHaveLength(1);
  });

  it('asks before it restores the built-in templates and sends DELETE with the version', async () => {
    const { api, state } = await open(templatesServer({ items: [template('Docs')], version: 4 }));
    await userEvent.click(screen.getByRole('button', { name: 'Restore built-in templates' }));
    const dialog = within(screen.getByRole('alertdialog', { name: 'Restore built-in templates' }));
    expect(
      dialog.getByText('The templates of ARC are replaced by Bug, Feature and Refactor.'),
    ).toBeInTheDocument();
    expect(api.requests(`DELETE ${ROUTE(ARC_ID)}`)).toHaveLength(0);

    await userEvent.click(dialog.getByRole('button', { name: 'Restore' }));
    await waitFor(() => {
      expect(api.requests(`DELETE ${ROUTE(ARC_ID)}`)).toHaveLength(1);
    });
    expect(new URL(api.requests(`DELETE ${ROUTE(ARC_ID)}`)[0]?.url ?? '').search).toBe(
      '?version=4',
    );
    expect(state().version).toBe(5);
    expect(await screen.findByRole('button', { name: 'Edit Bug' })).toBeInTheDocument();
  });

  it('hides Restore while nothing is saved', async () => {
    await open();
    expect(
      screen.queryByRole('button', { name: 'Restore built-in templates' }),
    ).not.toBeInTheDocument();
  });

  it('disables New template at the limit and says why', async () => {
    const full = Array.from({ length: 20 }, (_, index) => template(`T${String(index)}`));
    await open(templatesServer({ items: full, version: 2 }));
    const add = screen.getByRole('button', { name: /^New template/ });
    expect(add).toBeDisabled();
    expect(add).toHaveAccessibleName('New template. At most 20 templates per project.');
  });

  it('refuses more than 20 labels in the form', async () => {
    await open(templatesServer(SAVED));
    await userEvent.click(screen.getByRole('button', { name: 'Edit Bug' }));
    const form = within(screen.getByRole('dialog', { name: 'Edit Bug' }));
    const labels = form.getByRole('combobox', { name: 'Labels' });
    await userEvent.clear(labels);
    await userEvent.type(
      labels,
      Array.from({ length: 21 }, (_, index) => `l${String(index)}`).join(', '),
    );
    expect(form.getByText('Use at most 20 labels.')).toBeInTheDocument();
    expect(form.getByRole('button', { name: 'Save' })).toBeDisabled();
  });

  it('shows another project after the select changes', async () => {
    const { api } = await open(templatesServer(SAVED, [ARC_ID, BEX_ID]));
    await choose(screen.getByRole('combobox', { name: 'Project' }), 'BEX - Bexley');
    const list = await screen.findByRole('list', { name: 'Templates of BEX' });
    expect(within(list).getAllByRole('listitem')).toHaveLength(1);
    expect(api.requests(`GET ${ROUTE(BEX_ID)}`)).toHaveLength(1);
  });

  it('asks for a project first when there is none', async () => {
    templatesServer(SAVED, []);
    renderApp('/settings#ticket-templates');
    expect(await screen.findByText('Add a project first.')).toBeInTheDocument();
  });

  it('is found by the settings filter for bug', async () => {
    templatesServer(SAVED);
    renderApp('/settings');
    const nav = screen.getByRole('navigation', { name: 'Settings sections' });
    await userEvent.type(within(nav).getByRole('searchbox'), 'bug');
    expect(
      within(nav)
        .getAllByRole('link')
        .map((link) => link.textContent),
    ).toEqual(['Ticket templates']);
  });
});
