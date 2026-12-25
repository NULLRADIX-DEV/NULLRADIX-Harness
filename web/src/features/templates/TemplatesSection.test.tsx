import { screen, waitFor, within } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { describe, expect, it } from 'vitest';
import { fakeApi, json, problem } from '../../test/fakeApi';
import { renderApp } from '../../test/renderApp';
import { choose } from '../../test/select';
import type { Project } from '../projects/queries';
import { templateKeys, type TicketTemplate } from './queries';

const ARC_ID = '0190a0b0-0000-7000-8000-000000000001';
const BEX_ID = '0190a0b0-0000-7000-8000-000000000002';
const ROUTE = (id: string) => `/api/v1/projects/${id}/ticket-templates`;

function project(id: string, key: string, name: string): Project {
  return { id, key, name, createdAt: 1, updatedAt: 1, version: 1, estimateConfirm: true };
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
  return {
    api,
    state: () => state,
    // another client saved: the next read and the next save see it
    change: (items: TicketTemplate[]) => {
      state = { items, version: state.version + 1 };
    },
  };
}

async function open(server = templatesServer()) {
  const { queryClient } = renderApp('/settings#ticket-templates');
  const list = await screen.findByRole('list', { name: 'Templates of ARC' });
  // what the change feed does when another client saved
  const refetch = async () => {
    const before = server.api.requests(`GET ${ROUTE(ARC_ID)}`).length;
    await queryClient.invalidateQueries({ queryKey: templateKeys.all });
    await waitFor(() => {
      expect(server.api.requests(`GET ${ROUTE(ARC_ID)}`).length).toBeGreaterThan(before);
    });
  };
  return { ...server, list, refetch };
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

const ARC_BOARD = '0190a0b0-0000-7000-8000-0000000000a1';
const BEX_BOARD = '0190a0b0-0000-7000-8000-0000000000b2';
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
    expect(add).toHaveAttribute('aria-disabled', 'true');
    await userEvent.click(add);
    expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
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
    expect(labels).toHaveAttribute('aria-invalid', 'true');
    expect(labels).toHaveAccessibleDescription('Use at most 20 labels.');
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

  it('keeps the version the form opened on and shows a conflict when the list changed', async () => {
    const { api, change, refetch } = await open(templatesServer(SAVED));
    await userEvent.click(screen.getByRole('button', { name: 'Edit Feature' }));
    const form = within(screen.getByRole('dialog', { name: 'Edit Feature' }));
    change([template('Other'), ...BUILTINS]);
    await refetch();
    await userEvent.type(form.getByRole('textbox', { name: 'Description' }), '!');
    await userEvent.click(form.getByRole('button', { name: 'Save' }));

    expect(await form.findByText('Changed meanwhile.')).toBeInTheDocument();
    expect((await lastPut(api)).version).toBe(1);
    expect(api.requests(`PUT ${ROUTE(ARC_ID)}`)).toHaveLength(1);

    await userEvent.click(form.getByRole('button', { name: 'Load current' }));
    await userEvent.click(form.getByRole('button', { name: 'Save' }));
    await waitFor(() => {
      expect(api.requests(`PUT ${ROUTE(ARC_ID)}`)).toHaveLength(2);
    });
    const body = await lastPut(api);
    expect(body.version).toBe(2);
    expect(names(body.items)).toEqual(['Other', 'Bug', 'Feature', 'Refactor']);
    expect(body.items[2]?.description).toBe('Feature description!');
  });

  it('says a template no longer exists instead of adding it again', async () => {
    const { api, change, refetch } = await open(templatesServer(SAVED));
    await userEvent.click(screen.getByRole('button', { name: 'Edit Feature' }));
    const form = within(screen.getByRole('dialog', { name: 'Edit Feature' }));
    change([BUG, REFACTOR]);
    await refetch();
    await userEvent.type(form.getByRole('textbox', { name: 'Description' }), '!');
    await userEvent.click(form.getByRole('button', { name: 'Save' }));
    await form.findByText('Changed meanwhile.');
    await userEvent.click(form.getByRole('button', { name: 'Load current' }));

    expect(await form.findByText('This template no longer exists.')).toBeInTheDocument();
    expect(form.getByRole('button', { name: 'Save' })).toBeDisabled();
    expect(api.requests(`PUT ${ROUTE(ARC_ID)}`)).toHaveLength(1);
  });

  it('keeps a name problem at the index that was sent', async () => {
    const { api, change } = await open(templatesServer(SAVED));
    await userEvent.click(screen.getByRole('button', { name: 'Edit Feature' }));
    const form = within(screen.getByRole('dialog', { name: 'Edit Feature' }));
    change([template('Other'), ...BUILTINS]);
    await userEvent.type(form.getByRole('textbox', { name: 'Name' }), '2');
    await userEvent.click(form.getByRole('button', { name: 'Save' }));
    await form.findByText('Changed meanwhile.');
    await userEvent.click(form.getByRole('button', { name: 'Load current' }));

    api.set(`PUT ${ROUTE(ARC_ID)}`, () => {
      change([template('Front'), template('Other'), ...BUILTINS]);
      return problem(422, 'ticket-templates-invalid', 'invalid', [
        { field: 'items[2].name', message: 'Taken here.' },
      ]);
    });
    await userEvent.click(form.getByRole('button', { name: 'Save' }));
    expect(await form.findByText('Taken here.')).toBeInTheDocument();
    await waitFor(() => {
      expect(api.requests(`GET ${ROUTE(ARC_ID)}`).length).toBeGreaterThan(2);
    });
    expect(form.getByText('Taken here.')).toBeInTheDocument();
  });

  it('sends the version of the restore question and shows a conflict', async () => {
    const { api, change, refetch } = await open(
      templatesServer({ items: [template('Docs')], version: 4 }),
    );
    await userEvent.click(screen.getByRole('button', { name: 'Restore built-in templates' }));
    const dialog = within(screen.getByRole('alertdialog', { name: 'Restore built-in templates' }));
    change([template('Docs'), template('More')]);
    await refetch();
    await userEvent.click(dialog.getByRole('button', { name: 'Restore' }));

    expect(await dialog.findByText('Changed meanwhile.')).toBeInTheDocument();
    expect(new URL(api.requests(`DELETE ${ROUTE(ARC_ID)}`)[0]?.url ?? '').search).toBe(
      '?version=4',
    );
  });

  it('refuses an Undo on a newer list and says so after the list is gone', async () => {
    const { api, change } = await open(templatesServer(SAVED));
    await userEvent.click(screen.getByRole('button', { name: 'Delete Feature' }));
    await screen.findByText('Feature deleted');
    change([BUG, template('Elsewhere'), REFACTOR]);
    const reads = api.requests(`GET ${ROUTE(ARC_ID)}`).length;
    await userEvent.click(screen.getByRole('button', { name: 'Undo' }));

    expect(
      await screen.findByText(/Changed meanwhile\. Feature was not restored\./),
    ).toBeInTheDocument();
    const puts = api.requests(`PUT ${ROUTE(ARC_ID)}`);
    expect(puts).toHaveLength(2);
    // the Undo reads the list again before it saves
    const order = api.fetch.mock.calls.map(
      ([request]) => `${request.method} ${new URL(request.url).pathname}`,
    );
    const secondPut = order.indexOf(
      `PUT ${ROUTE(ARC_ID)}`,
      order.indexOf(`PUT ${ROUTE(ARC_ID)}`) + 1,
    );
    expect(
      order.slice(0, secondPut).filter((call) => call === `GET ${ROUTE(ARC_ID)}`).length,
    ).toBeGreaterThan(reads);
    expect(((await puts[1]?.clone().json()) as { version: number }).version).toBe(2);
  });

  it('puts the focus on the moved row and after a delete', async () => {
    const { list } = await open(templatesServer(SAVED));
    await userEvent.click(within(list).getByRole('button', { name: 'Move Feature up' }));
    await waitFor(() => {
      expect(within(list).getByRole('button', { name: 'Move Feature up' })).toBeDisabled();
    });
    await waitFor(() => {
      expect(within(list).getByRole('button', { name: 'Move Feature down' })).toHaveFocus();
    });
    await userEvent.click(within(list).getByRole('button', { name: 'Delete Feature' }));
    await waitFor(() => {
      expect(within(list).getByRole('button', { name: 'Edit Bug' })).toHaveFocus();
    });
  });

  it('counts labels once ignoring case before the limit', async () => {
    await open(templatesServer(SAVED));
    await userEvent.click(screen.getByRole('button', { name: 'Edit Bug' }));
    const form = within(screen.getByRole('dialog', { name: 'Edit Bug' }));
    const labels = form.getByRole('combobox', { name: 'Labels' });
    await userEvent.clear(labels);
    const twenty = Array.from({ length: 20 }, (_, index) => `l${String(index)}`);
    await userEvent.type(labels, [...twenty, 'L0', 'l1'].join(', '));
    expect(form.queryByText('Use at most 20 labels.')).not.toBeInTheDocument();
    expect(form.getByRole('button', { name: 'Save' })).toBeEnabled();
  });

  it('checks the trimmed length of the name', async () => {
    await open(templatesServer(SAVED));
    await userEvent.click(screen.getByRole('button', { name: 'Edit Bug' }));
    const form = within(screen.getByRole('dialog', { name: 'Edit Bug' }));
    const name = form.getByRole('textbox', { name: 'Name' });
    await userEvent.clear(name);
    await userEvent.type(name, `  ${'n'.repeat(60)}  `);
    expect(form.getByRole('button', { name: 'Save' })).toBeEnabled();
    await userEvent.type(name, 'n');
    expect(form.getByText('Use at most 60 characters.')).toBeInTheDocument();
    expect(form.getByRole('button', { name: 'Save' })).toBeDisabled();
  });

  it('offers the labels of the project boards and the keywords, once each', async () => {
    const { api } = templatesServer(SAVED, [ARC_ID, BEX_ID]);
    const board = (id: string, projectId: string) => ({ id, projectId });
    api.set('GET /api/v1/boards', () =>
      json(200, { items: [board(ARC_BOARD, ARC_ID), board(BEX_BOARD, BEX_ID)] }),
    );
    const values = (labels: string[]) =>
      json(200, { labels, assignees: [], noteLabels: [], specs: [], targetBranches: [] });
    api.set(`GET /api/v1/projects/${ARC_ID}/boards/${ARC_BOARD}/known-values`, () =>
      values(['arc-only', 'shared']),
    );
    api.set(`GET /api/v1/projects/${BEX_ID}/boards/${BEX_BOARD}/known-values`, () =>
      values(['bex-only']),
    );
    api.set('GET /api/v1/known-values', () =>
      json(200, {
        labelKeywords: ['shared', 'model:opus'],
        labels: [],
        models: ['opus'],
        codexModels: [],
      }),
    );
    renderApp('/settings#ticket-templates');
    await userEvent.click(await screen.findByRole('button', { name: 'New template' }));
    const form = within(screen.getByRole('dialog', { name: 'New template' }));
    await userEvent.click(form.getByRole('combobox', { name: 'Labels' }));
    const options = (await screen.findAllByRole('option')).map((each) => each.textContent);
    expect(options.filter((text) => text.startsWith('shared'))).toHaveLength(1);
    expect(options.some((text) => text.startsWith('arc-only'))).toBe(true);
    expect(options.some((text) => text.startsWith('model:opus'))).toBe(true);
    expect(options.some((text) => text.startsWith('bex-only'))).toBe(false);
    const claude = screen.getByRole('group', { name: 'Claude' });
    expect(within(claude).getByRole('option', { name: 'model:opus' })).toBeInTheDocument();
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
