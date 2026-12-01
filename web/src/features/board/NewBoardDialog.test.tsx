import { screen, waitFor, within } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { describe, expect, it } from 'vitest';
import { PROJECT_ID } from '../../test/boardServer';
import { choose } from '../../test/select';
import { boardAdminServer, project } from '../../test/boardAdminServer';
import { json, problem } from '../../test/fakeApi';
import { gate } from '../../test/gate';
import { renderApp } from '../../test/renderApp';

const OPS_ID = '0190a0b0-0000-7000-8000-000000000002';

async function openDialog() {
  await userEvent.click(await screen.findByRole('button', { name: 'Boards' }));
  await userEvent.click(screen.getByRole('menuitem', { name: 'New board' }));
  return within(await screen.findByRole('dialog', { name: 'New board' }));
}

describe('NewBoardDialog', () => {
  it('creates a board in the chosen project and switches to it', async () => {
    const server = boardAdminServer({
      projects: [project(), project({ id: OPS_ID, key: 'OPS', name: 'Operations' })],
    });
    renderApp('/board');
    const dialog = await openDialog();
    // the project of the shown board is preselected
    expect(await dialog.findByRole('combobox', { name: 'Project' })).toHaveTextContent(
      'ARC - Arches',
    );
    await choose(dialog.getByRole('combobox', { name: 'Project' }), 'OPS - Operations');
    await userEvent.type(dialog.getByRole('textbox', { name: 'Board name' }), 'Roadmap');
    await userEvent.click(dialog.getByRole('button', { name: 'Create board' }));

    await waitFor(() => {
      expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
    });
    const [request] = server.api.requests(`POST /api/v1/projects/${OPS_ID}/boards`);
    expect(await request?.clone().json()).toEqual({ name: 'Roadmap' });
    expect(await screen.findByText(/^Board Roadmap created./)).toBeInTheDocument();
    const created = server.boards().find((entry) => entry.name === 'Roadmap');
    expect(created?.projectKey).toBe('OPS');
    expect(screen.getByRole('combobox', { name: 'Board' })).toHaveTextContent('Roadmap');
  });

  it('makes the project first when none exists', async () => {
    const server = boardAdminServer({ projects: [], boards: [] });
    renderApp('/board');
    expect(await screen.findByRole('heading', { name: 'No board yet' })).toBeInTheDocument();
    await userEvent.click(screen.getByRole('button', { name: 'New board' }));
    const dialog = within(await screen.findByRole('dialog', { name: 'New board' }));
    expect(await dialog.findByRole('combobox', { name: 'Project' })).toHaveTextContent(
      'New project...',
    );
    await userEvent.type(dialog.getByRole('textbox', { name: 'Project key' }), 'arc');
    expect(dialog.getByRole('textbox', { name: 'Project key' })).toHaveValue('ARC');
    await userEvent.type(dialog.getByRole('textbox', { name: 'Project name' }), 'Arches');
    await userEvent.type(dialog.getByRole('textbox', { name: 'Board name' }), 'Main');
    await userEvent.click(dialog.getByRole('button', { name: 'Create board' }));

    await waitFor(() => {
      expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
    });
    const [made] = server.api.requests('POST /api/v1/projects');
    expect(await made?.clone().json()).toEqual({ key: 'ARC', name: 'Arches' });
    expect(server.boards()).toHaveLength(1);
    expect(screen.getByRole('combobox', { name: 'Board' })).toHaveTextContent('Main');
  });

  it('asks for a valid key, a project name and a board name before it sends anything', async () => {
    const server = boardAdminServer({ projects: [], boards: [] });
    renderApp('/board');
    await screen.findByRole('heading', { name: 'No board yet' });
    await userEvent.click(screen.getByRole('button', { name: 'New board' }));
    const dialog = within(await screen.findByRole('dialog', { name: 'New board' }));
    const create = dialog.getByRole('button', { name: 'Create board' });
    await dialog.findByRole('textbox', { name: 'Project key' });
    expect(create).toBeDisabled();

    await userEvent.type(dialog.getByRole('textbox', { name: 'Board name' }), '   ');
    await userEvent.type(dialog.getByRole('textbox', { name: 'Project name' }), 'Arches');
    await userEvent.type(dialog.getByRole('textbox', { name: 'Project key' }), '1A');
    expect(create).toBeDisabled();
    await userEvent.clear(dialog.getByRole('textbox', { name: 'Board name' }));
    await userEvent.type(dialog.getByRole('textbox', { name: 'Board name' }), 'Main');
    // a key starts with a letter
    expect(create).toBeDisabled();
    await userEvent.clear(dialog.getByRole('textbox', { name: 'Project key' }));
    await userEvent.type(dialog.getByRole('textbox', { name: 'Project key' }), 'A');
    expect(create).toBeDisabled();
    await userEvent.type(dialog.getByRole('textbox', { name: 'Project key' }), 'R');
    expect(create).toBeEnabled();
    expect(server.api.requests('POST /api/v1/projects')).toHaveLength(0);
  });

  it('shows the refusal of the name at the board name', async () => {
    const server = boardAdminServer();
    server.refuseNext('POST board', problem(422, 'board-name-empty', 'the board name is empty'));
    renderApp('/board');
    const dialog = await openDialog();
    await userEvent.type(await dialog.findByRole('textbox', { name: 'Board name' }), 'Roadmap');
    await userEvent.click(dialog.getByRole('button', { name: 'Create board' }));

    expect(await dialog.findByRole('alert')).toHaveTextContent('The name must not be empty.');
    expect(dialog.getByRole('textbox', { name: 'Board name' })).toHaveValue('Roadmap');
    expect(screen.getByRole('dialog', { name: 'New board' })).toBeInTheDocument();
  });

  it('shows other refusals for the whole form and keeps the input', async () => {
    const server = boardAdminServer();
    server.refuseNext('POST board', problem(404, 'project-not-found', 'no such project'));
    renderApp('/board');
    const dialog = await openDialog();
    await userEvent.type(await dialog.findByRole('textbox', { name: 'Board name' }), 'Roadmap');
    await userEvent.click(dialog.getByRole('button', { name: 'Create board' }));
    expect(await dialog.findByRole('alert')).toHaveTextContent(
      'This project no longer exists. The list is up to date now.',
    );

    server.refuseNext('POST board', new Response('nope', { status: 500 }));
    await userEvent.click(dialog.getByRole('button', { name: 'Create board' }));
    await waitFor(() => {
      expect(dialog.getByRole('alert')).toHaveTextContent('Could not create the board.');
    });
    expect(dialog.getByRole('textbox', { name: 'Board name' })).toHaveValue('Roadmap');
  });

  it('shows a taken project key at the key and makes no board', async () => {
    const server = boardAdminServer({ projects: [], boards: [] });
    server.refuseNext('POST project', problem(409, 'project-exists', 'ARC is taken'));
    renderApp('/board');
    await screen.findByRole('heading', { name: 'No board yet' });
    await userEvent.click(screen.getByRole('button', { name: 'New board' }));
    const dialog = within(await screen.findByRole('dialog', { name: 'New board' }));
    await userEvent.type(await dialog.findByRole('textbox', { name: 'Project key' }), 'ARC');
    await userEvent.type(dialog.getByRole('textbox', { name: 'Project name' }), 'Arches');
    await userEvent.type(dialog.getByRole('textbox', { name: 'Board name' }), 'Main');
    await userEvent.click(dialog.getByRole('button', { name: 'Create board' }));

    expect(await dialog.findByRole('alert')).toHaveTextContent(
      'A project with this key exists already.',
    );
    expect(server.boards()).toHaveLength(0);
  });

  it('does not make the project twice when the board is refused', async () => {
    const server = boardAdminServer({ projects: [], boards: [] });
    renderApp('/board');
    await screen.findByRole('heading', { name: 'No board yet' });
    await userEvent.click(screen.getByRole('button', { name: 'New board' }));
    const dialog = within(await screen.findByRole('dialog', { name: 'New board' }));
    await userEvent.type(await dialog.findByRole('textbox', { name: 'Project key' }), 'ARC');
    await userEvent.type(dialog.getByRole('textbox', { name: 'Project name' }), 'Arches');
    await userEvent.type(dialog.getByRole('textbox', { name: 'Board name' }), 'Main');
    server.refuseNext('POST board', problem(422, 'board-name-empty', 'refused'));
    await userEvent.click(dialog.getByRole('button', { name: 'Create board' }));
    expect(await dialog.findByRole('alert')).toBeInTheDocument();
    await waitFor(() => {
      expect(dialog.getByRole('combobox', { name: 'Project' })).toHaveTextContent('ARC - Arches');
    });

    await userEvent.click(dialog.getByRole('button', { name: 'Create board' }));
    await waitFor(() => {
      expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
    });
    expect(server.api.requests('POST /api/v1/projects')).toHaveLength(1);
    expect(server.boards()).toHaveLength(1);
  });

  it('closes on Cancel and on Escape without a request', async () => {
    const server = boardAdminServer();
    renderApp('/board');
    const dialog = await openDialog();
    await userEvent.click(dialog.getByRole('button', { name: 'Cancel' }));
    expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
    await openDialog();
    await userEvent.keyboard('{Escape}');
    expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
    expect(server.api.requests(`POST /api/v1/projects/${PROJECT_ID}/boards`)).toHaveLength(0);
  });

  it('waits for the projects before it decides what to ask', async () => {
    const server = boardAdminServer();
    const hold = gate();
    server.api.set('GET /api/v1/projects', async () => {
      await hold.opened;
      return json(200, { items: [project()] });
    });
    renderApp('/board');
    const dialog = await openDialog();
    expect(dialog.getByText('Loading the projects...')).toBeInTheDocument();
    expect(dialog.queryByRole('textbox', { name: 'Project key' })).not.toBeInTheDocument();
    expect(dialog.queryByRole('combobox', { name: 'Project' })).not.toBeInTheDocument();
    expect(dialog.getByRole('button', { name: 'Create board' })).toBeDisabled();

    hold.open();
    const name = await dialog.findByRole('textbox', { name: 'Board name' });
    expect(dialog.queryByRole('textbox', { name: 'Project key' })).not.toBeInTheDocument();
    expect(dialog.getByRole('combobox', { name: 'Project' })).toHaveTextContent('ARC - Arches');
    expect(name).toHaveFocus();
  });

  it('puts the focus on the key when the first project has to be made', async () => {
    const server = boardAdminServer({ projects: [], boards: [] });
    const hold = gate();
    server.api.set('GET /api/v1/projects', async () => {
      await hold.opened;
      return json(200, { items: [] });
    });
    renderApp('/board');
    await screen.findByRole('heading', { name: 'No board yet' });
    await userEvent.click(screen.getByRole('button', { name: 'New board' }));
    const dialog = within(await screen.findByRole('dialog', { name: 'New board' }));
    expect(dialog.getByRole('button', { name: 'Cancel' })).toHaveFocus();
    hold.open();
    expect(await dialog.findByRole('textbox', { name: 'Project key' })).toHaveFocus();
  });

  it('moves the focus to the page when the first board takes the place of the button', async () => {
    boardAdminServer({ projects: [], boards: [] });
    renderApp('/board');
    await screen.findByRole('heading', { name: 'No board yet' });
    await userEvent.click(screen.getByRole('button', { name: 'New board' }));
    const dialog = within(await screen.findByRole('dialog', { name: 'New board' }));
    await userEvent.type(await dialog.findByRole('textbox', { name: 'Project key' }), 'ARC');
    await userEvent.type(dialog.getByRole('textbox', { name: 'Project name' }), 'Arches');
    await userEvent.type(dialog.getByRole('textbox', { name: 'Board name' }), 'Main');
    await userEvent.click(dialog.getByRole('button', { name: 'Create board' }));
    await waitFor(() => {
      expect(screen.getByRole('heading', { name: 'ARC board', level: 1 })).toHaveFocus();
    });
  });
});
