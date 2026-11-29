import { screen, waitFor, within } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { afterEach, describe, expect, it, vi } from 'vitest';
import {
  REPOSITORY_ID,
  RUNNER_ID,
  boardAdminServer,
  boardNumber,
} from '../../test/boardAdminServer';
import { BOARD_ID, PROJECT_ID } from '../../test/boardServer';
import { json, problem } from '../../test/fakeApi';
import { gate } from '../../test/gate';
import { renderApp } from '../../test/renderApp';

const REPOSITORY = `/api/v1/projects/${PROJECT_ID}/boards/${BOARD_ID}/repository`;

async function openDialog() {
  await userEvent.click(await screen.findByRole('button', { name: 'Boards' }));
  await userEvent.click(screen.getByRole('menuitem', { name: 'Repository' }));
  return within(await screen.findByRole('dialog', { name: 'Repository of Main' }));
}

async function typeFolder(text: string) {
  await userEvent.type(
    await screen.findByRole('textbox', { name: 'Folder in the checkout' }),
    text,
  );
}

describe('BoardRepositoryDialog', () => {
  it('points the board to a folder on the local machine', async () => {
    const server = boardAdminServer();
    renderApp('/board');
    const dialog = await openDialog();
    expect(dialog.getByText(/No repository yet/)).toBeInTheDocument();
    const set = dialog.getByRole('button', { name: 'Set repository' });
    expect(set).toBeDisabled();
    expect(dialog.queryByRole('button', { name: 'Remove repository' })).not.toBeInTheDocument();
    await typeFolder(' /work/arches/src ');
    await userEvent.click(set);

    await waitFor(() => {
      expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
    });
    const [request] = server.api.requests(`PUT ${REPOSITORY}`);
    expect(await request?.clone().json()).toEqual({
      runnerId: RUNNER_ID,
      path: '/work/arches/src',
      version: 1,
    });
    expect(await screen.findByText('Repository of Main set.')).toBeInTheDocument();
  });

  it('shows where the repository is checked out and removes it', async () => {
    const server = boardAdminServer({
      boards: [
        boardNumber(1, {
          id: BOARD_ID,
          name: 'Main',
          repositoryId: REPOSITORY_ID,
          repositoryName: 'Arches',
        }),
      ],
    });
    server.api.set('GET /api/v1/repositories', () =>
      json(200, {
        items: [
          {
            id: REPOSITORY_ID,
            name: 'Arches',
            checkouts: [{ runnerId: RUNNER_ID, path: 'C:/work/arches' }],
          },
        ],
      }),
    );
    renderApp('/board');
    const dialog = await openDialog();
    expect(dialog.getByText('Works in Arches.')).toBeInTheDocument();
    expect(await dialog.findByDisplayValue('C:/work/arches')).toBeInTheDocument();
    await userEvent.click(dialog.getByRole('button', { name: 'Remove repository' }));

    await waitFor(() => {
      expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
    });
    const [request] = server.api.requests(`DELETE ${REPOSITORY}`);
    expect(new URL(request?.url ?? 'http://none').searchParams.get('version')).toBe('1');
    expect(await screen.findByText('Repository of Main removed.')).toBeInTheDocument();
  });

  it('shows what the daemon says about the folder and keeps the input', async () => {
    const server = boardAdminServer();
    server.refuseNext(
      'PUT repository',
      problem(422, 'not-a-git-project', 'the folder is not inside a git repository'),
    );
    renderApp('/board');
    const dialog = await openDialog();
    await typeFolder('/tmp');
    await userEvent.click(dialog.getByRole('button', { name: 'Set repository' }));
    expect(await dialog.findByRole('alert')).toHaveTextContent(
      'the folder is not inside a git repository',
    );
    expect(dialog.getByRole('textbox', { name: 'Folder in the checkout' })).toHaveValue('/tmp');
  });

  it('shows a generic text when the daemon fails', async () => {
    const server = boardAdminServer();
    server.refuseNext('PUT repository', new Response('broken', { status: 500 }));
    renderApp('/board');
    const dialog = await openDialog();
    await typeFolder('/tmp');
    await userEvent.click(dialog.getByRole('button', { name: 'Set repository' }));
    expect(await dialog.findByRole('alert')).toHaveTextContent('Could not change the repository.');
  });

  it('closes on Cancel and on Escape', async () => {
    const server = boardAdminServer();
    renderApp('/board');
    const dialog = await openDialog();
    await userEvent.click(dialog.getByRole('button', { name: 'Cancel' }));
    expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
    await openDialog();
    await userEvent.keyboard('{Escape}');
    expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
    expect(server.api.requests(`PUT ${REPOSITORY}`)).toHaveLength(0);
  });

  it('takes a pasted path without the quotes of Copy as path', async () => {
    const server = boardAdminServer();
    renderApp('/board');
    const dialog = await openDialog();
    await typeFolder(String.raw`"C:\work\arches"`);
    await userEvent.click(dialog.getByRole('button', { name: 'Set repository' }));
    await waitFor(() => {
      expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
    });
    const [request] = server.api.requests(`PUT ${REPOSITORY}`);
    expect(await request?.clone().json()).toMatchObject({ path: String.raw`C:\work\arches` });
  });

  it('says why it cannot set the repository yet', async () => {
    const server = boardAdminServer();
    const hold = gate();
    server.api.set('GET /api/v1/runners', async () => {
      await hold.opened;
      return json(200, { items: [{ id: RUNNER_ID, name: 'local', os: 'linux', local: true }] });
    });
    renderApp('/board');
    const dialog = await openDialog();
    const set = dialog.getByRole('button', { name: 'Set repository' });
    expect(set).toBeDisabled();
    expect(dialog.getByText('Looking up this machine...')).toBeInTheDocument();
    hold.open();
    expect(await dialog.findByText('Enter the folder to set the repository.')).toBeInTheDocument();
    await typeFolder('/work/arches');
    expect(dialog.getByText('Any folder inside the checkout works.')).toBeInTheDocument();
    expect(set).toBeEnabled();
  });

  it('says so when the daemon has no local machine', async () => {
    const server = boardAdminServer();
    server.api.set('GET /api/v1/runners', () =>
      json(200, {
        items: [{ id: RUNNER_ID, name: 'build', os: 'linux', local: false }],
      }),
    );
    renderApp('/board');
    const dialog = await openDialog();
    await typeFolder('/work/arches');
    expect(
      await dialog.findByText('The daemon has no local machine to take a folder from.'),
    ).toBeInTheDocument();
    expect(dialog.getByRole('button', { name: 'Set repository' })).toBeDisabled();
  });

  it('shows the machine refusals without the id of the machine', async () => {
    const server = boardAdminServer();
    server.refuseNext(
      'PUT repository',
      problem(503, 'runner-unreachable', `runner ${RUNNER_ID} is not connected to this daemon`),
    );
    renderApp('/board');
    const dialog = await openDialog();
    await typeFolder('/work/arches');
    await userEvent.click(dialog.getByRole('button', { name: 'Set repository' }));
    expect(await dialog.findByRole('alert')).toHaveTextContent(
      'This machine is not connected to the daemon. Try again in a moment.',
    );

    server.refuseNext('PUT repository', problem(404, 'runner-not-found', `runner ${RUNNER_ID}`));
    await userEvent.click(dialog.getByRole('button', { name: 'Set repository' }));
    await waitFor(() => {
      expect(dialog.getByRole('alert')).toHaveTextContent(
        'The daemon does not know this machine any more. Reload the page.',
      );
    });
    expect(dialog.getByRole('alert')).not.toHaveTextContent(RUNNER_ID);
  });

  describe('in the desktop app', () => {
    afterEach(() => {
      Reflect.deleteProperty(window, '__TAURI_INTERNALS__');
    });

    it('offers no folder dialog in a plain browser', async () => {
      boardAdminServer();
      renderApp('/board');
      const dialog = await openDialog();
      expect(dialog.queryByRole('button', { name: 'Browse...' })).not.toBeInTheDocument();
    });

    it('fills the folder from the dialog of the shell, starting at the current one', async () => {
      const invoke = vi.fn(() => Promise.resolve('D:/picked/arches'));
      Reflect.set(window, '__TAURI_INTERNALS__', { invoke });
      boardAdminServer();
      renderApp('/board');
      const dialog = await openDialog();
      await typeFolder('C:/work/arches');
      await userEvent.click(dialog.getByRole('button', { name: 'Browse...' }));
      expect(await dialog.findByDisplayValue('D:/picked/arches')).toBeInTheDocument();
      expect(invoke).toHaveBeenCalledWith('pick_folder', { start: 'C:/work/arches' });
    });

    it('keeps the folder when the person cancels the dialog', async () => {
      Reflect.set(window, '__TAURI_INTERNALS__', { invoke: () => Promise.resolve(null) });
      boardAdminServer();
      renderApp('/board');
      const dialog = await openDialog();
      await typeFolder('C:/work/arches');
      await userEvent.click(dialog.getByRole('button', { name: 'Browse...' }));
      await waitFor(() => {
        expect(dialog.getByRole('button', { name: 'Browse...' })).toBeEnabled();
      });
      expect(dialog.getByDisplayValue('C:/work/arches')).toBeInTheDocument();
      expect(dialog.queryByRole('alert')).not.toBeInTheDocument();
    });

    it('shows why the shell gave no folder', async () => {
      Reflect.set(window, '__TAURI_INTERNALS__', {
        invoke: vi.fn().mockRejectedValue({
          code: 'invalid-folder',
          message: 'The folder name is not valid text.',
        }),
      });
      boardAdminServer();
      renderApp('/board');
      const dialog = await openDialog();
      await userEvent.click(dialog.getByRole('button', { name: 'Browse...' }));
      expect(await dialog.findByRole('alert')).toHaveTextContent(
        'The folder name is not valid text.',
      );
      expect(dialog.getByRole('button', { name: 'Browse...' })).toBeInTheDocument();
    });

    it('stops offering the dialog when the shell does not allow this window to ask', async () => {
      Reflect.set(window, '__TAURI_INTERNALS__', {
        invoke: vi.fn().mockRejectedValue('pick_folder not allowed on window main'),
      });
      boardAdminServer();
      renderApp('/board');
      const dialog = await openDialog();
      await userEvent.click(dialog.getByRole('button', { name: 'Browse...' }));
      await waitFor(() => {
        expect(dialog.queryByRole('button', { name: 'Browse...' })).not.toBeInTheDocument();
      });
      expect(dialog.queryByRole('alert')).not.toBeInTheDocument();
      expect(dialog.getByRole('textbox', { name: 'Folder in the checkout' })).toBeInTheDocument();
    });
  });
});
