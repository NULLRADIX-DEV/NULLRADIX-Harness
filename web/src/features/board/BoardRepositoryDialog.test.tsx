import { screen, waitFor, within } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { describe, expect, it } from 'vitest';
import {
  REPOSITORY_ID,
  RUNNER_ID,
  boardAdminServer,
  boardNumber,
} from '../../test/boardAdminServer';
import { BOARD_ID, PROJECT_ID } from '../../test/boardServer';
import { json, problem } from '../../test/fakeApi';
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
    expect(await dialog.findByText('Works in Arches at C:/work/arches.')).toBeInTheDocument();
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
});
