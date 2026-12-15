import { act, screen, waitFor, within } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { describe, expect, it } from 'vitest';
import { FakeEventSource } from '../../test/eventSource';
import { fakeApi, json, problem } from '../../test/fakeApi';
import { renderApp } from '../../test/renderApp';
import { CONFLICT_MESSAGE } from './ProjectsSection';
import { projectKeys, type Project } from './queries';

const ARC_ID = '0190a0b0-0000-7000-8000-000000000001';

function project(overrides: Partial<Project> = {}): Project {
  return {
    id: ARC_ID,
    key: 'ARC',
    name: 'Arches',
    createdAt: 1,
    updatedAt: 1,
    version: 1,
    estimateConfirm: true,
    ...overrides,
  };
}

// In-memory daemon for the projects routes.
function projectsServer(initial: Project[] = [project()]) {
  let items = [...initial];
  const api = fakeApi({
    'GET /api/v1/projects': () => json(200, { items }),
    'POST /api/v1/projects': async (request) => {
      const body = (await request.json()) as { key: string; name: string };
      const created = project({
        id: `0190a0b0-0000-7000-8000-00000000000${String(items.length + 2)}`,
        ...body,
      });
      items = [...items, created];
      return json(201, created);
    },
    [`PATCH /api/v1/projects/${ARC_ID}`]: async (request) => {
      const body = (await request.json()) as { name: string; version: number };
      const current = items.find((item) => item.id === ARC_ID);
      if (!current) return problem(404, 'project-not-found', 'no such project');
      if (current.version !== body.version) return problem(409, 'version-conflict', 'stale');
      const renamed = { ...current, name: body.name, version: current.version + 1 };
      items = items.map((item) => (item.id === ARC_ID ? renamed : item));
      return json(200, renamed);
    },
    [`DELETE /api/v1/projects/${ARC_ID}`]: (request) => {
      const version = Number(new URL(request.url).searchParams.get('version'));
      const current = items.find((item) => item.id === ARC_ID);
      if (!current) return problem(404, 'project-not-found', 'no such project');
      if (current.version !== version) return problem(409, 'version-conflict', 'stale');
      items = items.filter((item) => item.id !== ARC_ID);
      return new Response(null, { status: 204 });
    },
  });
  return {
    api,
    // Simulates a change made by another client.
    bumpElsewhere(name: string) {
      items = items.map((item) => ({ ...item, name, version: item.version + 1 }));
    },
  };
}

function projectList() {
  return screen.findByRole('list', { name: 'Projects' });
}

async function createForm() {
  await userEvent.click(screen.getByRole('button', { name: 'New project' }));
  return within(screen.getByRole('dialog', { name: 'New project' }));
}

describe('ProjectsSection', () => {
  it('lists projects with key and name', async () => {
    projectsServer();
    renderApp('/settings#projects');
    const list = await projectList();
    expect(within(list).getByText('ARC')).toBeInTheDocument();
    expect(within(list).getByText('Arches')).toBeInTheDocument();
  });

  it('shows an empty state without projects', async () => {
    projectsServer([]);
    renderApp('/settings#projects');
    expect(await screen.findByText('No projects yet.')).toBeInTheDocument();
  });

  it('creates a project with an upper-case key', async () => {
    const { api } = projectsServer([]);
    renderApp('/settings#projects');
    await screen.findByText('No projects yet.');
    const form = await createForm();
    await userEvent.type(form.getByRole('textbox', { name: 'Key' }), 'nx1');
    expect(form.getByRole('textbox', { name: 'Key' })).toHaveValue('NX1');
    await userEvent.type(form.getByRole('textbox', { name: 'Name' }), 'Nexus');
    await userEvent.click(form.getByRole('button', { name: 'Create project' }));

    const list = await projectList();
    expect(within(list).getByText('NX1')).toBeInTheDocument();
    expect(within(list).getByText('Nexus')).toBeInTheDocument();
    const [request] = api.requests('POST /api/v1/projects');
    expect(await request?.clone().json()).toEqual({ key: 'NX1', name: 'Nexus' });
    expect(screen.queryByRole('dialog', { name: 'New project' })).not.toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'New project' })).toHaveFocus();
  });

  it('patches the estimate confirmation with the version of the project', async () => {
    const { api } = projectsServer();
    api.set(`PATCH /api/v1/projects/${ARC_ID}`, async (request) => {
      const body = (await request.json()) as { estimateConfirm: boolean };
      return json(200, project({ estimateConfirm: body.estimateConfirm, version: 2 }));
    });
    renderApp('/settings#projects');
    await projectList();
    const confirm = screen.getByRole('switch', { name: 'Confirm estimates of ARC' });
    expect(confirm).toBeChecked();
    await userEvent.click(confirm);

    await waitFor(() => {
      expect(api.requests(`PATCH /api/v1/projects/${ARC_ID}`)).toHaveLength(1);
    });
    const [request] = api.requests(`PATCH /api/v1/projects/${ARC_ID}`);
    expect(await request?.clone().json()).toEqual({ estimateConfirm: false, version: 1 });
  });

  it('says so when the estimate setting changed in the meantime', async () => {
    const { api } = projectsServer();
    api.set(`PATCH /api/v1/projects/${ARC_ID}`, () => problem(409, 'version-conflict', 'stale'));
    renderApp('/settings#projects');
    await projectList();
    await userEvent.click(screen.getByRole('switch', { name: 'Confirm estimates of ARC' }));

    expect(await screen.findByText(CONFLICT_MESSAGE)).toBeInTheDocument();
  });

  it('sends nothing on Enter while it asks about dropping the input', async () => {
    const { api } = projectsServer();
    renderApp('/settings#projects');
    await projectList();
    await userEvent.click(screen.getByRole('button', { name: 'Rename ARC' }));
    const form = within(screen.getByRole('dialog', { name: 'Rename ARC' }));
    await userEvent.type(form.getByRole('textbox', { name: 'Name' }), ' 2');
    await userEvent.keyboard('{Escape}');
    expect(form.getByRole('alertdialog', { name: 'Discard input' })).toBeInTheDocument();
    await userEvent.type(form.getByRole('textbox', { name: 'Name' }), '{Enter}');
    expect(api.requests(`PATCH /api/v1/projects/${ARC_ID}`)).toHaveLength(0);

    await userEvent.click(form.getByRole('button', { name: 'Keep editing' }));
    expect(form.getByRole('textbox', { name: 'Name' })).toHaveFocus();
    await userEvent.keyboard('{Escape}{Escape}');
    expect(form.getByRole('textbox', { name: 'Name' })).toHaveFocus();
    expect(form.queryByRole('alertdialog', { name: 'Discard input' })).not.toBeInTheDocument();
  });

  it('shows the problem detail of a validation error', async () => {
    const { api } = projectsServer([]);
    api.set('POST /api/v1/projects', () =>
      problem(422, 'project-key-invalid', 'Project keys are 2 to 6 characters'),
    );
    renderApp('/settings#projects');
    await screen.findByText('No projects yet.');
    const form = await createForm();
    await userEvent.type(form.getByRole('textbox', { name: 'Key' }), '1A');
    await userEvent.type(form.getByRole('textbox', { name: 'Name' }), 'Broken');
    await userEvent.click(form.getByRole('button', { name: 'Create project' }));

    expect(await form.findByRole('alert')).toHaveTextContent('Project keys are 2 to 6 characters');
    expect(form.getByRole('textbox', { name: 'Key' })).toHaveValue('1A');
  });

  it('shows the detail when the key is taken', async () => {
    const { api } = projectsServer();
    api.set('POST /api/v1/projects', () => problem(409, 'project-exists', 'ARC is taken'));
    renderApp('/settings#projects');
    await projectList();
    const form = await createForm();
    await userEvent.type(form.getByRole('textbox', { name: 'Key' }), 'ARC');
    await userEvent.type(form.getByRole('textbox', { name: 'Name' }), 'Again');
    await userEvent.click(form.getByRole('button', { name: 'Create project' }));
    expect(await form.findByRole('alert')).toHaveTextContent('ARC is taken');
  });

  it('renames a project with its version', async () => {
    const { api } = projectsServer();
    renderApp('/settings#projects');
    await projectList();
    await userEvent.click(screen.getByRole('button', { name: 'Rename ARC' }));
    const form = within(screen.getByRole('dialog', { name: 'Rename ARC' }));
    const input = form.getByRole('textbox', { name: 'Name' });
    await userEvent.clear(input);
    await userEvent.type(input, 'Arches 2');
    await userEvent.click(form.getByRole('button', { name: 'Save' }));

    expect(await screen.findByText('Arches 2')).toBeInTheDocument();
    expect(screen.queryByRole('dialog', { name: 'Rename ARC' })).not.toBeInTheDocument();
    const [request] = api.requests(`PATCH /api/v1/projects/${ARC_ID}`);
    expect(await request?.clone().json()).toEqual({ name: 'Arches 2', version: 1 });
  });

  it('reports a rename conflict, refetches and succeeds on retry', async () => {
    const server = projectsServer();
    renderApp('/settings#projects');
    await projectList();
    const listCalls = () => server.api.requests('GET /api/v1/projects').length;
    await userEvent.click(screen.getByRole('button', { name: 'Rename ARC' }));
    server.bumpElsewhere('Arches elsewhere');
    const before = listCalls();

    const form = within(screen.getByRole('dialog', { name: 'Rename ARC' }));
    const input = form.getByRole('textbox', { name: 'Name' });
    await userEvent.clear(input);
    await userEvent.type(input, 'Mine');
    await userEvent.click(form.getByRole('button', { name: 'Save' }));

    expect(await form.findByRole('alert')).toHaveTextContent(CONFLICT_MESSAGE);
    await waitFor(() => {
      expect(listCalls()).toBeGreaterThan(before);
    });
    expect(await screen.findByText('Arches elsewhere')).toBeInTheDocument();

    await userEvent.click(form.getByRole('button', { name: 'Save' }));
    expect(await screen.findByText('Mine')).toBeInTheDocument();
    const patches = server.api.requests(`PATCH /api/v1/projects/${ARC_ID}`);
    expect(await patches.at(-1)?.clone().json()).toEqual({ name: 'Mine', version: 2 });
  });

  it('deletes a project after confirmation', async () => {
    const { api } = projectsServer();
    renderApp('/settings#projects');
    await projectList();
    await userEvent.click(screen.getByRole('button', { name: 'Delete ARC' }));
    const confirm = within(screen.getByRole('alertdialog', { name: 'Delete ARC' }));
    expect(confirm.getByText(/This cannot be undone/)).toBeInTheDocument();

    await userEvent.click(confirm.getByRole('button', { name: 'Cancel' }));
    expect(api.requests(`DELETE /api/v1/projects/${ARC_ID}`)).toHaveLength(0);

    await userEvent.click(screen.getByRole('button', { name: 'Delete ARC' }));
    await userEvent.click(
      within(screen.getByRole('alertdialog', { name: 'Delete ARC' })).getByRole('button', {
        name: 'Delete',
      }),
    );
    expect(await screen.findByText('No projects yet.')).toBeInTheDocument();
    const [request] = api.requests(`DELETE /api/v1/projects/${ARC_ID}`);
    expect(new URL(request?.url ?? '').search).toBe('?version=1');
  });

  it('reports a delete conflict', async () => {
    const server = projectsServer();
    renderApp('/settings#projects');
    await projectList();
    await userEvent.click(screen.getByRole('button', { name: 'Delete ARC' }));
    server.bumpElsewhere('Arches elsewhere');
    const confirm = within(screen.getByRole('alertdialog', { name: 'Delete ARC' }));
    await userEvent.click(confirm.getByRole('button', { name: 'Delete' }));
    expect(await confirm.findByRole('alert')).toHaveTextContent(CONFLICT_MESSAGE);
    expect(await confirm.findByText('Arches elsewhere')).toBeInTheDocument();
  });

  it('sends a project that still has boards to Manage boards', async () => {
    const server = projectsServer();
    server.api.set(`DELETE /api/v1/projects/${ARC_ID}`, () =>
      problem(409, 'project-has-boards', 'the project still has boards'),
    );
    renderApp('/settings#projects');
    await projectList();
    await userEvent.click(screen.getByRole('button', { name: 'Delete ARC' }));
    const confirm = within(screen.getByRole('alertdialog', { name: 'Delete ARC' }));
    await userEvent.click(confirm.getByRole('button', { name: 'Delete' }));
    expect(await confirm.findByRole('alert')).toHaveTextContent(
      'Delete them first under Manage boards.',
    );
    expect(screen.getByRole('button', { name: 'Manage boards' })).toBeInTheDocument();
  });

  it('refetches the list when the change stream reports a project change', async () => {
    const server = projectsServer();
    renderApp('/settings#projects');
    await projectList();
    await waitFor(() => {
      expect(FakeEventSource.instances).not.toHaveLength(0);
    });
    server.bumpElsewhere('Arches live');
    act(() => {
      FakeEventSource.latest().emit(
        'change',
        { seq: 3, entity: 'project', entityId: ARC_ID, op: 'update', at: 2 },
        '3',
      );
    });
    expect(await screen.findByText('Arches live')).toBeInTheDocument();
    expect(projectKeys.list()).toEqual(['projects', 'list']);
  });

  it('only saves a changed, non-empty name', async () => {
    projectsServer();
    renderApp('/settings#projects');
    await projectList();
    await userEvent.click(screen.getByRole('button', { name: 'Rename ARC' }));
    const form = within(screen.getByRole('dialog', { name: 'Rename ARC' }));
    const input = form.getByRole('textbox', { name: 'Name' });
    const save = form.getByRole('button', { name: 'Save' });
    expect(input).toHaveFocus();
    expect(save).toBeDisabled();

    await userEvent.clear(input);
    await userEvent.type(input, '   ');
    expect(save).toBeDisabled();

    await userEvent.type(input, 'New');
    expect(save).toBeEnabled();
  });

  it('returns focus to the rename button after escape and after saving', async () => {
    projectsServer();
    renderApp('/settings#projects');
    await projectList();
    const trigger = screen.getByRole('button', { name: 'Rename ARC' });
    await userEvent.click(trigger);
    await userEvent.keyboard('{Escape}');
    expect(screen.queryByRole('dialog', { name: 'Rename ARC' })).not.toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Rename ARC' })).toHaveFocus();

    await userEvent.click(screen.getByRole('button', { name: 'Rename ARC' }));
    await userEvent.keyboard('{Control>}a{/Control}Renamed{Enter}');
    expect(await screen.findByText('Renamed')).toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Rename ARC' })).toHaveFocus();
  });

  it('focuses cancel in the delete confirmation and returns focus on escape or cancel', async () => {
    const { api } = projectsServer();
    renderApp('/settings#projects');
    await projectList();
    await userEvent.click(screen.getByRole('button', { name: 'Delete ARC' }));
    const confirm = within(screen.getByRole('alertdialog', { name: 'Delete ARC' }));
    expect(confirm.getByRole('button', { name: 'Cancel' })).toHaveFocus();

    await userEvent.keyboard('{Escape}');
    expect(screen.queryByRole('alertdialog', { name: 'Delete ARC' })).not.toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Delete ARC' })).toHaveFocus();

    await userEvent.keyboard('{Enter}');
    expect(screen.getByRole('button', { name: 'Cancel' })).toHaveFocus();
    await userEvent.keyboard('{Enter}');
    expect(screen.getByRole('button', { name: 'Delete ARC' })).toHaveFocus();
    expect(api.requests(`DELETE /api/v1/projects/${ARC_ID}`)).toHaveLength(0);
  });
});
