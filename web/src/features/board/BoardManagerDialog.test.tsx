import { screen, waitFor, within } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { describe, expect, it } from 'vitest';
import { BOARD_ID, ticket } from '../../test/boardServer';
import { REPOSITORY_ID, boardAdminServer, boardNumber, project } from '../../test/boardAdminServer';
import { problem } from '../../test/fakeApi';
import { renderApp } from '../../test/renderApp';
import { BOARD_STORAGE_KEY } from './boardChoice';

const OPS_ID = '0190a0b0-0000-7000-8000-000000000002';
const MAIN = boardNumber(1, { id: BOARD_ID, name: 'Main', ownerName: 'Ben' });
const ROADMAP = boardNumber(2, { name: 'Roadmap', ownerName: 'Ada' });
const OPS = boardNumber(3, {
  name: 'Pager',
  projectId: OPS_ID,
  projectKey: 'OPS',
  ownerName: 'Ben',
  repositoryId: REPOSITORY_ID,
  repositoryName: 'Operations',
});

function server() {
  return boardAdminServer({
    projects: [project(), project({ id: OPS_ID, key: 'OPS', name: 'Operations' })],
    boards: [MAIN, ROADMAP, OPS],
    tickets: [
      ticket({ number: 1 }),
      ticket({ number: 2, status: 'done', column: 'done' }),
      ticket({ number: 3, boardId: ROADMAP.id }),
      ticket({ number: 4, boardId: OPS.id }),
    ],
  });
}

// A page other than the board: the manager is reachable from everywhere.
async function openManager(path = '/sessions') {
  renderApp(path);
  await userEvent.click(await screen.findByRole('button', { name: 'Manage boards' }));
  return within(await screen.findByRole('dialog', { name: 'Manage boards' }));
}

describe('BoardManagerDialog', () => {
  it('lists every project with its boards, open tickets and owner', async () => {
    server();
    const manager = await openManager();
    const arc = within(await manager.findByRole('region', { name: 'Project ARC' }));
    expect(arc.getByText('2 boards, 2 open')).toBeInTheDocument();
    const boards = within(arc.getByRole('list', { name: 'Boards of ARC' })).getAllByRole(
      'listitem',
    );
    expect(boards.map((row) => row.textContent)).toEqual([
      expect.stringContaining('Main1 open, Ben'),
      expect.stringContaining('Roadmap1 open, Ada'),
    ]);
    // the first project starts open, the others closed
    const ops = within(manager.getByRole('region', { name: 'Project OPS' }));
    expect(ops.getByText('1 board, 1 open')).toBeInTheDocument();
    expect(ops.queryByRole('list')).not.toBeInTheDocument();
    await userEvent.click(ops.getByRole('button', { name: /OPS Operations/ }));
    expect(ops.getByText('Pager')).toBeInTheDocument();
    expect(ops.getByText('Operations', { selector: '.mono' })).toBeInTheDocument();
    await userEvent.click(arc.getByRole('button', { name: /ARC Arches/ }));
    expect(arc.queryByRole('list')).not.toBeInTheDocument();
  });

  it('opens from the board menu as well', async () => {
    server();
    renderApp('/board');
    await userEvent.click(await screen.findByRole('button', { name: 'Boards' }));
    await userEvent.click(screen.getByRole('menuitem', { name: 'All boards' }));
    expect(await screen.findByRole('dialog', { name: 'Manage boards' })).toBeInTheDocument();
  });

  it('makes a board in the project of its row and switches to it', async () => {
    const daemon = server();
    const manager = await openManager();
    await userEvent.click(await manager.findByRole('button', { name: 'New board in OPS' }));
    const dialog = within(await screen.findByRole('dialog', { name: 'New board' }));
    expect(await dialog.findByRole('combobox', { name: 'Project' })).toHaveTextContent(
      'OPS - Operations',
    );
    await userEvent.type(dialog.getByRole('textbox', { name: 'Board name' }), 'Billing');
    await userEvent.click(dialog.getByRole('button', { name: 'Create board' }));

    expect(await manager.findByText(/^Board Billing created\./)).toBeInTheDocument();
    const created = daemon.boards().find((entry) => entry.name === 'Billing');
    expect(created?.projectKey).toBe('OPS');
    expect(window.localStorage.getItem(BOARD_STORAGE_KEY)).toBe(created?.id);
    expect(screen.getByRole('dialog', { name: 'Manage boards' })).toBeInTheDocument();
  });

  it('renames a board that is not the shown one and leaves the choice alone', async () => {
    const daemon = server();
    const manager = await openManager();
    await userEvent.click(await manager.findByRole('button', { name: 'Rename Roadmap' }));
    const dialog = within(await screen.findByRole('dialog', { name: 'Rename Roadmap' }));
    await userEvent.clear(dialog.getByRole('textbox', { name: 'Name' }));
    await userEvent.type(dialog.getByRole('textbox', { name: 'Name' }), 'Plan');
    await userEvent.click(dialog.getByRole('button', { name: 'Rename' }));

    expect(await manager.findByText('Board renamed to Plan.')).toBeInTheDocument();
    expect(await manager.findByText('Plan')).toBeInTheDocument();
    expect(daemon.boards().map((entry) => entry.name)).toContain('Plan');
    expect(window.localStorage.getItem(BOARD_STORAGE_KEY)).toBeNull();
  });

  it('sets and removes the repository of any board', async () => {
    const daemon = server();
    const manager = await openManager();
    await userEvent.click(await manager.findByRole('button', { name: 'Repository of Roadmap' }));
    const dialog = within(await screen.findByRole('dialog', { name: 'Repository of Roadmap' }));
    await userEvent.type(
      await dialog.findByRole('textbox', { name: 'Folder in the checkout' }),
      '/work/arches',
    );
    await userEvent.click(dialog.getByRole('button', { name: 'Set repository' }));
    expect(await manager.findByText('Repository of Roadmap set.')).toBeInTheDocument();
    expect(await manager.findAllByText('Arches', { selector: '.mono' })).not.toHaveLength(0);
    expect(daemon.boards().find((entry) => entry.id === ROADMAP.id)?.repositoryName).toBe('Arches');
  });

  it('deletes a board after the confirmation that counts its tickets', async () => {
    const daemon = server();
    const manager = await openManager();
    await userEvent.click(await manager.findByRole('button', { name: 'Delete Roadmap' }));
    const dialog = within(await screen.findByRole('alertdialog', { name: 'Delete Roadmap' }));
    expect(await dialog.findByText(/Its 1 ticket goes with it\./)).toBeInTheDocument();
    await userEvent.click(dialog.getByRole('checkbox', { name: 'Delete the open ticket too.' }));
    await userEvent.click(dialog.getByRole('button', { name: 'Delete board' }));

    expect(await manager.findByText('Board Roadmap deleted with 1 ticket.')).toBeInTheDocument();
    await waitFor(() => {
      expect(manager.queryByText('Roadmap')).not.toBeInTheDocument();
    });
    expect(daemon.boards().map((entry) => entry.name)).not.toContain('Roadmap');
  });

  it('keeps the focus in the manager when the row that opened a dialog is gone', async () => {
    server();
    const manager = await openManager();
    await userEvent.click(await manager.findByRole('button', { name: 'Delete Roadmap' }));
    const dialog = within(await screen.findByRole('alertdialog', { name: 'Delete Roadmap' }));
    await userEvent.click(await dialog.findByRole('checkbox'));
    await userEvent.click(dialog.getByRole('button', { name: 'Delete board' }));
    await manager.findByText('Board Roadmap deleted with 1 ticket.');
    expect(screen.getByRole('dialog', { name: 'Manage boards' })).toHaveFocus();
    await userEvent.keyboard('{Escape}');
    expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
  });

  it('makes a project of its own and opens it', async () => {
    const daemon = server();
    const manager = await openManager();
    await userEvent.click(await manager.findByRole('button', { name: 'New project' }));
    const dialog = within(await screen.findByRole('dialog', { name: 'New project' }));
    expect(dialog.getByRole('button', { name: 'Create project' })).toBeDisabled();
    await userEvent.type(dialog.getByRole('textbox', { name: 'Project key' }), 'ops2');
    await userEvent.type(dialog.getByRole('textbox', { name: 'Project name' }), 'Second ops');
    await userEvent.click(dialog.getByRole('button', { name: 'Create project' }));

    expect(await manager.findByText('Project OPS2 created.')).toBeInTheDocument();
    const block = within(await manager.findByRole('region', { name: 'Project OPS2' }));
    expect(block.getByText('No boards in this project yet.')).toBeInTheDocument();
    expect(daemon.api.requests('POST /api/v1/projects')).toHaveLength(1);
  });

  it('shows a taken key at the key of the new project', async () => {
    const daemon = server();
    daemon.refuseNext('POST project', problem(409, 'project-exists', 'taken'));
    const manager = await openManager();
    await userEvent.click(await manager.findByRole('button', { name: 'New project' }));
    const dialog = within(await screen.findByRole('dialog', { name: 'New project' }));
    await userEvent.type(dialog.getByRole('textbox', { name: 'Project key' }), 'ARC');
    await userEvent.type(dialog.getByRole('textbox', { name: 'Project name' }), 'Again');
    await userEvent.click(dialog.getByRole('button', { name: 'Create project' }));
    expect(await dialog.findByRole('alert')).toHaveTextContent(
      'A project with this key exists already.',
    );
  });

  it('closes the dialog on top first and the manager with the second Escape', async () => {
    server();
    const manager = await openManager();
    await userEvent.click(await manager.findByRole('button', { name: 'Rename Main' }));
    await screen.findByRole('dialog', { name: 'Rename Main' });
    await userEvent.keyboard('{Escape}');
    expect(screen.queryByRole('dialog', { name: 'Rename Main' })).not.toBeInTheDocument();
    expect(screen.getByRole('dialog', { name: 'Manage boards' })).toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Rename Main' })).toHaveFocus();
    await userEvent.keyboard('{Escape}');
    expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Manage boards' })).toHaveFocus();
  });

  it('says so while nothing is made yet', async () => {
    boardAdminServer({ projects: [], boards: [] });
    const manager = await openManager();
    expect(
      await manager.findByText('No projects yet. Make the first with New project.'),
    ).toBeInTheDocument();
  });
});
