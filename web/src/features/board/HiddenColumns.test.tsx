import { screen, waitFor, within } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { boardServer, entry, ticket } from '../../test/boardServer';
import { interfaceServer, json } from '../../test/fakeApi';
import { renderApp } from '../../test/renderApp';

const NAMES = ['Backlog', 'Waiting', 'In planning', 'Planned', 'In progress', 'Blocked', 'Done'];

async function setup(seed: Parameters<typeof interfaceServer>[0] = {}) {
  const settings = interfaceServer({ saved: true, ...seed });
  const board = boardServer({
    entries: [
      entry(ticket({ number: 1, title: 'Plan it', status: 'in-planning', column: 'in-planning' })),
      entry(ticket({ number: 2, title: 'Skip it', status: 'not-needed', column: 'not-needed' })),
      entry(ticket({ number: 3, title: 'Do it' })),
    ],
  });
  for (const [route, handler] of Object.entries(settings.routes)) board.api.set(route, handler);
  board.api.set('GET /api/v1/me/inbox', () =>
    json(200, {
      items: [],
      counts: { merge: 0, setup: 0, question: 0, accept: 0, blocked: 0, planning: 0, note: 0 },
      total: 0,
      orderVersion: 1,
    }),
  );
  const view = renderApp('/board');
  await screen.findByText('Do it');
  return view;
}

function regions(): string[] {
  return screen.queryAllByRole('region').map((region) => region.getAttribute('aria-label') ?? '');
}

function columns(): HTMLElement {
  const node = document.querySelector<HTMLElement>('.db-columns');
  if (node === null) throw new Error('no columns');
  return node;
}

beforeEach(() => {
  vi.spyOn(navigator, 'userAgent', 'get').mockReturnValue('Mozilla/5.0 (Windows NT 10.0)');
});

describe('hidden columns', () => {
  it('shows all eight columns by default', async () => {
    await setup();
    expect(regions()).toEqual([...NAMES.slice(0, 6), 'Done', 'Not needed']);
    expect(columns().style.getPropertyValue('--db-column-count')).toBe('8');
    expect(columns().style.getPropertyValue('--db-columns-template').split('minmax')).toHaveLength(
      9,
    );
  });

  it('leaves Not needed off the board', async () => {
    await setup({ hideNotNeeded: true });
    await waitFor(() => {
      expect(screen.queryByRole('region', { name: 'Not needed' })).not.toBeInTheDocument();
    });
    expect(regions()).toEqual(NAMES);
    expect(screen.queryByText('Skip it')).not.toBeInTheDocument();
    expect(columns().style.getPropertyValue('--db-column-count')).toBe('7');
    expect(columns().style.getPropertyValue('--db-columns-template').split('minmax')).toHaveLength(
      8,
    );
  });

  it('leaves In planning off the board', async () => {
    await setup({ hideInPlanning: true });
    await waitFor(() => {
      expect(screen.queryByRole('region', { name: 'In planning' })).not.toBeInTheDocument();
    });
    expect(regions()).toEqual([
      'Backlog',
      'Waiting',
      'Planned',
      'In progress',
      'Blocked',
      'Done',
      'Not needed',
    ]);
    expect(screen.queryByText('Plan it')).not.toBeInTheDocument();
  });

  it('leaves both off together', async () => {
    await setup({ hideInPlanning: true, hideNotNeeded: true });
    await waitFor(() => {
      expect(regions()).toHaveLength(6);
    });
    expect(columns().style.getPropertyValue('--db-column-count')).toBe('6');
  });

  it('still finds a ticket of a hidden column in the palette', async () => {
    await setup({ hideNotNeeded: true });
    await waitFor(() => {
      expect(screen.queryByRole('region', { name: 'Not needed' })).not.toBeInTheDocument();
    });
    await userEvent.keyboard('{Control>}k{/Control}');
    await userEvent.type(
      screen.getByRole('combobox', { name: 'Search boards, tickets, settings and actions' }),
      'Skip it',
    );
    const results = within(await screen.findByRole('listbox', { name: 'Results' }));
    expect(await results.findByRole('option', { name: /ARC-0002/ })).toBeInTheDocument();
  });

  it('tells a board filter that matches only hidden tickets that nothing matches', async () => {
    const settings = interfaceServer({ hideNotNeeded: true, saved: true });
    const board = boardServer({
      entries: [
        entry(ticket({ number: 2, title: 'Skip it', status: 'not-needed', column: 'not-needed' })),
      ],
    });
    for (const [route, handler] of Object.entries(settings.routes)) board.api.set(route, handler);
    renderApp('/board?q=Skip');
    expect(await screen.findByText('No tickets match these filters')).toBeInTheDocument();
  });

  it('names a ticket created into a hidden column, which the board does not show', async () => {
    const user = userEvent.setup();
    const settings = interfaceServer({ hideInPlanning: true, saved: true });
    const board = boardServer({ entries: [entry(ticket({ number: 1, title: 'Do it' }))] });
    for (const [route, handler] of Object.entries(settings.routes)) board.api.set(route, handler);
    board.api.set(
      'POST /api/v1/projects/0190a0b0-0000-7000-8000-000000000001/boards/0190a0b0-0000-7000-8000-0000000000b1/tickets',
      () =>
        json(
          201,
          ticket({
            number: 2,
            title: 'Think first',
            status: 'in-planning',
            column: 'in-planning',
          }),
        ),
    );
    renderApp('/board');
    const backlog = await screen.findByRole('region', { name: 'Backlog' });
    await user.click(within(backlog).getByRole('button', { name: 'Add ticket to Backlog' }));
    await user.type(
      within(backlog).getByRole('textbox', { name: 'New ticket in Backlog' }),
      'Think first{Enter}',
    );
    expect(await screen.findByText('ARC-0002 created - in a hidden column')).toBeInTheDocument();
    expect(screen.queryByText('ARC-0002 created')).not.toBeInTheDocument();
  });
});
