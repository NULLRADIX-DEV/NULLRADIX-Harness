import { screen, waitFor, within } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { describe, expect, it } from 'vitest';
import { BOARD_ID, PROJECT_ID } from '../../test/boardServer';
import { boardAdminServer } from '../../test/boardAdminServer';
import { problem } from '../../test/fakeApi';
import { renderApp } from '../../test/renderApp';
import { BOARD_CONFLICT_MESSAGE } from './boardMessages';

const RENAME = `PATCH /api/v1/projects/${PROJECT_ID}/boards/${BOARD_ID}`;

async function openDialog() {
  await userEvent.click(await screen.findByRole('button', { name: 'Boards' }));
  await userEvent.click(screen.getByRole('menuitem', { name: 'Rename board' }));
  return within(await screen.findByRole('dialog', { name: 'Rename Main' }));
}

describe('RenameBoardDialog', () => {
  it('renames the board with its version and keeps it chosen', async () => {
    const server = boardAdminServer();
    renderApp('/board');
    const dialog = await openDialog();
    const name = dialog.getByRole('textbox', { name: 'Name' });
    expect(name).toHaveValue('Main');
    await userEvent.clear(name);
    await userEvent.type(name, 'Roadmap');
    await userEvent.click(dialog.getByRole('button', { name: 'Rename' }));

    await waitFor(() => {
      expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
    });
    const [request] = server.api.requests(RENAME);
    expect(await request?.clone().json()).toEqual({ name: 'Roadmap', version: 1 });
    expect(await screen.findByText('Board renamed to Roadmap.')).toBeInTheDocument();
    expect(screen.getByRole('combobox', { name: 'Board' })).toHaveDisplayValue('Roadmap');
  });

  it('offers no rename while the name is empty or unchanged', async () => {
    const server = boardAdminServer();
    renderApp('/board');
    const dialog = await openDialog();
    const rename = dialog.getByRole('button', { name: 'Rename' });
    expect(rename).toBeDisabled();
    await userEvent.clear(dialog.getByRole('textbox', { name: 'Name' }));
    expect(rename).toBeDisabled();
    await userEvent.type(dialog.getByRole('textbox', { name: 'Name' }), '  Main ');
    expect(rename).toBeDisabled();
    await userEvent.type(dialog.getByRole('textbox', { name: 'Name' }), 'x');
    expect(rename).toBeEnabled();
    expect(server.api.requests(RENAME)).toHaveLength(0);
  });

  it('shows a refused name at the field and keeps the input', async () => {
    const server = boardAdminServer();
    server.refuseNext('PATCH board', problem(422, 'value-too-long', 'too long'));
    renderApp('/board');
    const dialog = await openDialog();
    await userEvent.type(dialog.getByRole('textbox', { name: 'Name' }), ' two');
    await userEvent.click(dialog.getByRole('button', { name: 'Rename' }));

    expect(await dialog.findByRole('alert')).toHaveTextContent(
      'The name has at most 200 characters.',
    );
    expect(dialog.getByRole('textbox', { name: 'Name' })).toHaveValue('Main two');
  });

  it('tells about a change made elsewhere and renames from the new version', async () => {
    const server = boardAdminServer();
    renderApp('/board');
    const dialog = await openDialog();
    server.bumpElsewhere(BOARD_ID, { openTickets: 2 });
    await userEvent.type(dialog.getByRole('textbox', { name: 'Name' }), ' two');
    await userEvent.click(dialog.getByRole('button', { name: 'Rename' }));
    expect(await dialog.findByRole('alert')).toHaveTextContent(BOARD_CONFLICT_MESSAGE);

    await userEvent.click(dialog.getByRole('button', { name: 'Rename' }));
    await waitFor(() => {
      expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
    });
    const requests = server.api.requests(RENAME);
    expect(await requests[1]?.clone().json()).toEqual({ name: 'Main two', version: 2 });
  });

  it('says so when the board is gone', async () => {
    const server = boardAdminServer();
    server.refuseNext('PATCH board', problem(404, 'board-not-found', 'gone'));
    renderApp('/board');
    const dialog = await openDialog();
    await userEvent.type(dialog.getByRole('textbox', { name: 'Name' }), ' two');
    await userEvent.click(dialog.getByRole('button', { name: 'Rename' }));
    expect(await dialog.findByRole('alert')).toHaveTextContent('This board no longer exists.');
  });

  it('closes on Cancel and on Escape', async () => {
    boardAdminServer();
    renderApp('/board');
    const dialog = await openDialog();
    await userEvent.click(dialog.getByRole('button', { name: 'Cancel' }));
    expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
    await openDialog();
    await userEvent.keyboard('{Escape}');
    expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
  });
});
