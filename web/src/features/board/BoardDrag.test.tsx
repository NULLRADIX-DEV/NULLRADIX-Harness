import { fireEvent, screen, waitFor, within } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { describe, expect, it, vi } from 'vitest';
import { boardServer, entry, ticket } from '../../test/boardServer';
import { json, problem } from '../../test/fakeApi';
import { gate } from '../../test/gate';
import { renderApp } from '../../test/renderApp';
import type { Ticket } from '../tickets/queries';

const MOVE = 'POST /api/v1/tickets/ARC-0001/move';

function transfer() {
  return { dataTransfer: { setData: vi.fn(), effectAllowed: '', dropEffect: '' } };
}

function region(name: string) {
  return screen.getByRole('region', { name });
}

function drag(card: HTMLElement, target: HTMLElement) {
  const data = transfer();
  fireEvent.dragStart(card, data);
  fireEvent.dragOver(target, data);
  fireEvent.drop(target, data);
}

async function setup(overrides: Partial<Ticket> = {}) {
  const server = boardServer({
    entries: [entry(ticket({ number: 1, title: 'Drag me', ...overrides }))],
  });
  renderApp('/board');
  const card = (await screen.findByText('Drag me')).closest<HTMLElement>('article');
  if (card === null) throw new Error('no card');
  return { server, card };
}

async function toasted(text: string) {
  const found = await screen.findAllByText(text);
  expect(found.length).toBeGreaterThan(0);
}

async function inColumn(name: string) {
  await waitFor(() => {
    expect(within(region(name)).getByText('Drag me')).toBeVisible();
  });
}

describe('dragging cards', () => {
  it('moves the card at once, with the usual toast and Undo', async () => {
    const answer = gate();
    const { server, card } = await setup();
    const real = server.api.get(MOVE);
    server.api.set(MOVE, async (request) => {
      await answer.opened;
      return real?.(request) ?? json(500, {});
    });
    drag(card, region('Planned'));
    await inColumn('Planned');
    expect(within(region('Backlog')).queryByText('Drag me')).toBeNull();
    answer.open();
    await toasted('ARC-0001 moved to Planned');
    await userEvent.click(screen.getByRole('button', { name: 'Undo' }));
    await inColumn('Backlog');
  });

  it('puts the card back with a danger toast when the daemon refuses', async () => {
    const { server, card } = await setup();
    server.api.set(MOVE, () => problem(409, 'version-conflict', 'the ticket changed'));
    drag(card, region('Planned'));
    expect(await screen.findByRole('alert')).toHaveTextContent('changed in the meantime');
    await inColumn('Backlog');
    expect(within(region('Planned')).queryByText('Drag me')).toBeNull();
  });

  it('marks the columns that take the card and the ones that do not', async () => {
    const { card } = await setup({
      column: 'waiting',
      dependsOpen: ['ARC-0002'],
      waiting: true,
    });
    fireEvent.dragStart(card, transfer());
    expect(region('In progress')).toHaveAttribute('data-drop', 'no');
    expect(region('Planned')).toHaveAttribute('data-drop', 'ok');
    expect(region('Waiting')).toHaveAttribute('data-drop', 'source');
    fireEvent.dragOver(region('Planned'), transfer());
    expect(region('Planned')).toHaveAttribute('data-drop', 'over');
    fireEvent.dragEnd(card);
    expect(region('Planned')).not.toHaveAttribute('data-drop');
  });

  it('ignores a drop on a column that does not take the card', async () => {
    const { server, card } = await setup({ dependsOpen: ['ARC-0002'], waiting: true });
    drag(card, region('In progress'));
    drag(card, region('Waiting'));
    expect(server.api.requests(MOVE)).toHaveLength(0);
  });

  it('opens the panel instead of guessing when Done needs acceptance', async () => {
    const { server, card } = await setup();
    drag(card, region('Done'));
    expect(
      await screen.findByText('Add an acceptance to move ARC-0001 to Done'),
    ).toBeInTheDocument();
    expect(server.api.requests(MOVE)).toHaveLength(0);
    expect(await screen.findByRole('dialog')).toBeInTheDocument();
  });

  it('moves to Done when the ticket has acceptance', async () => {
    const { card } = await setup({ acceptance: 'It shows' });
    drag(card, region('Done'));
    await toasted('ARC-0001 moved to Done');
  });

  it('moves the focused card with Shift+Arrow and keeps focus on it', async () => {
    const { card } = await setup();
    within(card)
      .getByRole('button', { name: /Drag me/ })
      .focus();
    await userEvent.keyboard('{Shift>}{ArrowRight}{/Shift}');
    await toasted('ARC-0001 moved to In planning');
    await inColumn('In planning');
    await waitFor(() => {
      expect(document.activeElement).toBe(
        within(region('In planning')).getByText('Drag me').closest('.db-card-open'),
      );
    });
    await userEvent.keyboard('{Shift>}{ArrowLeft}{/Shift}');
    await inColumn('Backlog');
  });
});
