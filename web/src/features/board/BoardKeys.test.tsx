import { fireEvent, screen, waitFor, within } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { describe, expect, it } from 'vitest';
import { boardServer, entry, ticket } from '../../test/boardServer';
import { json } from '../../test/fakeApi';
import { gate } from '../../test/gate';
import { renderApp } from '../../test/renderApp';
import { dispatchRun } from '../../test/runFixtures';
import type { Ticket } from '../tickets/queries';

const STEP_RIGHT = '{Shift>}{ArrowRight}{/Shift}';

function key(number: number): string {
  return `ARC-${String(number).padStart(4, '0')}`;
}

function move(number: number): string {
  return `POST /api/v1/tickets/${key(number)}/move`;
}

async function setup(
  overrides: Record<number, Partial<Ticket>> = {},
  prepare: (server: ReturnType<typeof boardServer>) => void = () => undefined,
) {
  const entries = [1, 2, 3].map((number) =>
    entry(ticket({ number, title: `Card ${String(number)}`, ...overrides[number] })),
  );
  const server = boardServer({ entries });
  prepare(server);
  renderApp('/board');
  await screen.findByText('Card 1');
  return server;
}

function card(title: string) {
  const found = screen.getByText(title).closest<HTMLElement>('article');
  if (found === null) throw new Error('no card');
  return found;
}

function region(name: string) {
  return screen.getByRole('region', { name });
}

function opener(title: string) {
  return within(card(title)).getByRole('button', { name: new RegExp(title) });
}

function select(...titles: string[]) {
  for (const title of titles) fireEvent.click(opener(title), { ctrlKey: true });
}

function focusOn(title: string) {
  opener(title).focus();
}

async function inColumn(name: string, ...titles: string[]) {
  await waitFor(() => {
    for (const title of titles) expect(within(region(name)).getByText(title)).toBeVisible();
  });
}

async function focusIn(name: string, title: string) {
  await waitFor(() => {
    expect(document.activeElement).toBe(
      within(region(name)).getByText(title).closest('.db-card-open'),
    );
  });
}

async function toasted(text: string | RegExp) {
  expect((await screen.findAllByText(text)).length).toBeGreaterThan(0);
}

function statusOf(server: ReturnType<typeof boardServer>, number: number) {
  return server.entries.get(key(number))?.ticket.status;
}

// Holds the answer of the move of each ticket back until the gate opens.
function hold(server: ReturnType<typeof boardServer>, numbers: number[]) {
  const answer = gate();
  for (const number of numbers) {
    const real = server.api.get(move(number));
    server.api.set(move(number), async (request) => {
      await answer.opened;
      return real?.(request) ?? json(500, {});
    });
  }
  return answer;
}

function runOn(number: number) {
  const base = dispatchRun();
  return dispatchRun({
    status: 'running',
    finishedAt: null,
    label: `${key(number)} work`,
    ...(base.dispatch ? { dispatch: { ...base.dispatch, subjectKey: key(number) } } : {}),
  });
}

describe('Shift+Arrow on a selection', () => {
  it('moves the whole selection one column and keeps focus on the focused card', async () => {
    const server = await setup();
    select('Card 1', 'Card 2');
    focusOn('Card 1');
    await userEvent.keyboard(STEP_RIGHT);
    await toasted('Moved 2 tickets to Planned');
    await inColumn('Planned', 'Card 1', 'Card 2');
    expect(within(region('Backlog')).getByText('Card 3')).toBeVisible();
    expect(statusOf(server, 1)).toBe('planned');
    expect(statusOf(server, 2)).toBe('planned');
    expect(statusOf(server, 3)).toBe('backlog');
    expect(server.api.requests(move(3))).toHaveLength(0);
    expect(screen.getByRole('button', { name: 'Undo' })).toBeInTheDocument();
    await focusIn('Planned', 'Card 1');
  });

  it('keeps the selection, so the next press moves the same group again', async () => {
    const server = await setup();
    select('Card 1', 'Card 2');
    focusOn('Card 1');
    await userEvent.keyboard(STEP_RIGHT);
    await focusIn('Planned', 'Card 1');
    await toasted('Moved 2 tickets to Planned');
    expect(screen.getByRole('toolbar')).toHaveTextContent('2 selected');
    await userEvent.keyboard(STEP_RIGHT);
    await toasted('Moved 2 tickets to Blocked');
    await inColumn('Blocked', 'Card 1', 'Card 2');
    expect(statusOf(server, 1)).toBe('blocked');
    expect(statusOf(server, 2)).toBe('blocked');
    expect(statusOf(server, 3)).toBe('backlog');
  });

  it('moves only the focused card when it is not part of the selection', async () => {
    const server = await setup();
    select('Card 1', 'Card 2');
    focusOn('Card 3');
    await userEvent.keyboard(STEP_RIGHT);
    await toasted('ARC-0003 moved to Planned');
    await inColumn('Planned', 'Card 3');
    expect(statusOf(server, 1)).toBe('backlog');
    expect(statusOf(server, 2)).toBe('backlog');
  });

  it('moves only the focused card when the selection spans several columns', async () => {
    const server = await setup({ 2: { status: 'blocked', column: 'blocked' } });
    select('Card 1', 'Card 2');
    focusOn('Card 1');
    await userEvent.keyboard(STEP_RIGHT);
    await toasted('ARC-0001 moved to Planned');
    await inColumn('Planned', 'Card 1');
    expect(statusOf(server, 2)).toBe('blocked');
    expect(server.api.requests(move(2))).toHaveLength(0);
  });

  it('moves the others and names the run that holds the focused card', async () => {
    const server = await setup({}, ({ api }) => {
      api.set('GET /api/v1/runs', () => json(200, { items: [runOn(2)] }));
    });
    await waitFor(() => {
      expect(card('Card 2')).toHaveAttribute('draggable', 'false');
    });
    select('Card 1', 'Card 2', 'Card 3');
    focusOn('Card 2');
    await userEvent.keyboard(STEP_RIGHT);
    await toasted(/Moved 2 of 3 - 1 skipped: ARC-0002\. ARC-0002: held by run "ARC-0002 work"/);
    expect(
      screen.queryByText(/cannot be dragged until/, { selector: '.toast-message' }),
    ).toBeNull();
    expect(server.api.requests(move(2))).toHaveLength(0);
    expect(statusOf(server, 1)).toBe('planned');
    expect(statusOf(server, 3)).toBe('planned');
    expect(statusOf(server, 2)).toBe('backlog');
  });

  it('says a run holds a single card and sends nothing', async () => {
    const server = await setup({}, ({ api }) => {
      api.set('GET /api/v1/runs', () => json(200, { items: [runOn(2)] }));
    });
    await waitFor(() => {
      expect(card('Card 2')).toHaveAttribute('draggable', 'false');
    });
    focusOn('Card 2');
    await userEvent.keyboard(STEP_RIGHT);
    await toasted('Run "ARC-0002 work" holds ARC-0002; it cannot be dragged until that has ended');
    expect(server.api.requests(move(2))).toHaveLength(0);
  });

  it('skips the cards Done would refuse and moves the rest', async () => {
    const blocked = { status: 'blocked', column: 'blocked' } as const;
    const server = await setup({ 1: blocked, 2: { ...blocked, acceptance: 'It shows' } });
    select('Card 1', 'Card 2');
    focusOn('Card 2');
    await userEvent.keyboard(STEP_RIGHT);
    await toasted('Moved 1 of 2 - 1 skipped: ARC-0001');
    expect(statusOf(server, 1)).toBe('blocked');
    expect(statusOf(server, 2)).toBe('done');
    expect(server.api.requests(move(1))).toHaveLength(0);
  });

  it('restores every card of a group step with Undo', async () => {
    const server = await setup();
    select('Card 1', 'Card 2');
    focusOn('Card 1');
    await userEvent.keyboard(STEP_RIGHT);
    await toasted('Moved 2 tickets to Planned');
    await userEvent.click(screen.getByRole('button', { name: 'Undo' }));
    await inColumn('Backlog', 'Card 1', 'Card 2');
    expect(statusOf(server, 1)).toBe('backlog');
    expect(statusOf(server, 2)).toBe('backlog');
  });

  it('does nothing at the edge of the board', async () => {
    const server = await setup();
    select('Card 1', 'Card 2');
    focusOn('Card 1');
    await userEvent.keyboard('{Shift>}{ArrowLeft}{/Shift}');
    expect(server.api.requests(move(1))).toHaveLength(0);
    expect(document.querySelector('.toast-message')).toBeNull();
    expect(screen.getByRole('toolbar')).toHaveTextContent('2 selected');
  });
});

describe('Shift+Arrow while the step before is not answered', () => {
  it('sends one request per selected card for two quick presses', async () => {
    const server = await setup();
    const answer = hold(server, [1, 2]);
    select('Card 1', 'Card 2');
    focusOn('Card 1');
    await userEvent.keyboard(STEP_RIGHT);
    await focusIn('Planned', 'Card 1');
    await userEvent.keyboard(STEP_RIGHT);
    answer.open();
    await toasted('Moved 2 tickets to Planned');
    expect(server.api.requests(move(1))).toHaveLength(1);
    expect(server.api.requests(move(2))).toHaveLength(1);
    expect(statusOf(server, 1)).toBe('planned');
  });

  it('sends one request for two quick presses on a single card', async () => {
    const server = await setup();
    const answer = hold(server, [1]);
    focusOn('Card 1');
    await userEvent.keyboard(STEP_RIGHT);
    await focusIn('Planned', 'Card 1');
    await userEvent.keyboard(STEP_RIGHT);
    answer.open();
    await toasted('ARC-0001 moved to Planned');
    expect(server.api.requests(move(1))).toHaveLength(1);
    expect(statusOf(server, 1)).toBe('planned');
  });

  it('takes a new step once the answer is in', async () => {
    const server = await setup();
    focusOn('Card 1');
    await userEvent.keyboard(STEP_RIGHT);
    await toasted('ARC-0001 moved to Planned');
    await focusIn('Planned', 'Card 1');
    await userEvent.keyboard(STEP_RIGHT);
    await inColumn('Blocked', 'Card 1');
    expect(server.api.requests(move(1))).toHaveLength(2);
  });
});
