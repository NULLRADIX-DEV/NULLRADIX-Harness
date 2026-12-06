import { act, cleanup, fireEvent, screen, waitFor, within } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { boardServer, entry, ticket } from '../../test/boardServer';
import {
  card,
  key,
  opener,
  region,
  runOn,
  select,
  setupBoard as setup,
} from '../../test/boardView';
import { json } from '../../test/fakeApi';
import { renderApp } from '../../test/renderApp';
import { dragStore } from './dragStore';
import { TOUCH_HOLD_MS, TOUCH_SLOP_PX } from './touchGesture';

const FINGER = { pointerType: 'touch', pointerId: 1, isPrimary: true };
const MOVE = `POST /api/v1/tickets/${key(1)}/move`;
const user = userEvent.setup({ advanceTimers: (ms) => vi.advanceTimersByTime(ms) });

// What the page has under the finger; jsdom has no hit testing of its own.
let under: Element | null = null;

beforeEach(() => {
  vi.useFakeTimers({ shouldAdvanceTime: true });
  under = null;
  Object.defineProperty(document, 'elementFromPoint', {
    configurable: true,
    writable: true,
    value: () => under,
  });
});

afterEach(() => {
  Reflect.deleteProperty(document, 'elementFromPoint');
  vi.useRealTimers();
});

function pressOn(target: Element, x = 20, y = 20) {
  fireEvent.pointerDown(target, { ...FINGER, clientX: x, clientY: y });
}

function wait() {
  act(() => {
    vi.advanceTimersByTime(TOUCH_HOLD_MS);
  });
}

function moveOver(target: Element | null, x = 300, y = 40) {
  under = target;
  fireEvent.pointerMove(document.body, { ...FINGER, clientX: x, clientY: y });
}

function lift(x = 300, y = 40) {
  fireEvent.pointerUp(document.body, { ...FINGER, clientX: x, clientY: y });
}

// A long press on the card of this title, which picks it up.
function pickUp(title: string) {
  pressOn(opener(title));
  wait();
}

function boardNode() {
  const node = document.querySelector<HTMLElement>('.db-columns');
  if (node === null) throw new Error('no board');
  return node;
}

function ghost() {
  return document.querySelector<HTMLElement>('.db-drag-ghost');
}

async function toasted(text: string | RegExp) {
  expect((await screen.findAllByText(text)).length).toBeGreaterThan(0);
}

async function inColumn(name: string, title: string) {
  await waitFor(() => {
    expect(within(region(name)).getByText(title)).toBeVisible();
  });
}

function statusOf(server: ReturnType<typeof boardServer>, number: number) {
  return server.entries.get(key(number))?.ticket.status;
}

function nothingMarked() {
  for (const section of document.querySelectorAll('section.db-column')) {
    expect(section).not.toHaveAttribute('data-drop');
  }
  expect(boardNode()).not.toHaveAttribute('data-pointer-drag');
  expect(document.querySelector('[data-dragging]')).toBeNull();
  expect(ghost()).not.toHaveAttribute('data-active');
  expect(ghost()).toBeEmptyDOMElement();
}

describe('a long press drags a card', () => {
  it('moves the card to the column it is lifted over, with the usual toast and Undo', async () => {
    const server = await setup();
    pickUp('Card 1');
    moveOver(region('Planned'));
    lift();
    await toasted(`${key(1)} moved to Planned`);
    expect(screen.getByRole('button', { name: 'Undo' })).toBeInTheDocument();
    await inColumn('Planned', 'Card 1');
    const sent = await Promise.all(server.api.requests(MOVE).map((request) => request.json()));
    expect(sent).toMatchObject([{ status: 'planned' }]);
    expect(sent).toHaveLength(1);
    expect(statusOf(server, 1)).toBe('planned');
    expect(statusOf(server, 2)).toBe('backlog');
    await user.click(screen.getByRole('button', { name: 'Undo' }));
    await inColumn('Backlog', 'Card 1');
  });

  it('marks the columns while the finger is down and clears them after the lift', async () => {
    await setup();
    pickUp('Card 1');
    expect(region('Backlog')).toHaveAttribute('data-drop', 'source');
    expect(region('Planned')).toHaveAttribute('data-drop', 'ok');
    expect(region('Waiting')).toHaveAttribute('data-drop', 'no');
    moveOver(region('Planned'));
    expect(region('Planned')).toHaveAttribute('data-drop', 'over');
    moveOver(region('Waiting'));
    expect(region('Planned')).toHaveAttribute('data-drop', 'ok');
    expect(region('Waiting')).toHaveAttribute('data-drop', 'no');
    expect(boardNode()).toHaveAttribute('data-pointer-drag');
    expect(document.querySelector('article[data-dragging]')).toHaveTextContent('Card 1');
    moveOver(region('Planned'));
    lift();
    await toasted(`${key(1)} moved to Planned`);
    nothingMarked();
  });

  it('shows the key and title under the finger, and how many more with a selection', async () => {
    await setup();
    select('Card 1', 'Card 2');
    pickUp('Card 1');
    expect(ghost()).toHaveAttribute('data-active');
    expect(ghost()).toHaveTextContent(`${key(1)}Card 1+1`);
    moveOver(region('Planned'), 120, 80);
    expect(ghost()?.style.transform).toBe('translate(120px, 80px)');
  });

  it('moves a whole selection when one of its cards is dragged', async () => {
    const server = await setup();
    select('Card 1', 'Card 2');
    pickUp('Card 1');
    moveOver(region('Planned'));
    lift();
    await toasted('Moved 2 tickets to Planned');
    expect(statusOf(server, 1)).toBe('planned');
    expect(statusOf(server, 2)).toBe('planned');
    expect(statusOf(server, 3)).toBe('backlog');
  });

  it('keeps the drag through a refresh of the board', async () => {
    const server = boardServer({
      entries: [
        entry(ticket({ number: 1, title: 'Card 1' })),
        entry(ticket({ number: 2, title: 'Card 2' })),
      ],
    });
    const { queryClient } = renderApp('/board');
    await screen.findByText('Card 1');
    pickUp('Card 1');
    moveOver(region('Planned'));
    server.bumpElsewhere(key(2), { title: 'Card 2 renamed' });
    await act(() => queryClient.invalidateQueries());
    await screen.findAllByText('Card 2 renamed');
    expect(dragStore.current()?.key).toBe(key(1));
    expect(region('Planned')).toHaveAttribute('data-drop', 'over');
    lift();
    await toasted(`${key(1)} moved to Planned`);
    expect(statusOf(server, 1)).toBe('planned');
  });

  it('opens the panel for Done when the ticket has no acceptance', async () => {
    const server = await setup();
    pickUp('Card 1');
    moveOver(region('Done'));
    lift();
    await toasted(`Add an acceptance to move ${key(1)} to Done`);
    expect(await screen.findByRole('dialog')).toBeInTheDocument();
    expect(server.api.requests(MOVE)).toHaveLength(0);
  });

  it('starts the run of a run column, with no Undo', async () => {
    const server = await setup({ 1: { status: 'planned', column: 'planned' } });
    pickUp('Card 1');
    moveOver(region('In progress'));
    lift();
    await toasted(`${key(1)} moved to In progress; the work run started`);
    expect(screen.queryByRole('button', { name: 'Undo' })).toBeNull();
    expect(server.api.requests(MOVE)).toHaveLength(1);
  });
});

describe('a touch that is not a long press', () => {
  it('drags nothing when the finger moves beyond the slop before the hold', async () => {
    const server = await setup();
    pressOn(opener('Card 1'), 20, 20);
    fireEvent.pointerMove(document.body, {
      ...FINGER,
      clientX: 20,
      clientY: 20 + TOUCH_SLOP_PX + 1,
    });
    wait();
    nothingMarked();
    expect(dragStore.current()).toBeNull();
    under = region('Planned');
    lift();
    expect(server.api.requests(MOVE)).toHaveLength(0);
    nothingMarked();
  });

  it('opens the panel on a tap and not on the click that ends a drag', async () => {
    await setup();
    pressOn(opener('Card 1'));
    lift(20, 20);
    fireEvent.click(opener('Card 1'));
    expect(await screen.findByRole('dialog')).toBeInTheDocument();
    cleanup();

    await setup();
    pickUp('Card 1');
    moveOver(region('Waiting'));
    lift();
    fireEvent.click(opener('Card 1'));
    expect(screen.queryByRole('dialog')).toBeNull();
    // the next touch clicks as usual
    pressOn(opener('Card 1'));
    lift(20, 20);
    fireEvent.click(opener('Card 1'));
    expect(await screen.findByRole('dialog')).toBeInTheDocument();
  });

  it('does not eat the tap after a drag that got no click', async () => {
    await setup();
    pickUp('Card 1');
    moveOver(region('Waiting'));
    lift();
    pressOn(opener('Card 1'));
    lift(20, 20);
    fireEvent.click(opener('Card 1'));
    expect(await screen.findByRole('dialog')).toBeInTheDocument();
  });

  it('ignores a mouse and a pen, which keep the HTML5 drag', async () => {
    await setup();
    for (const pointerType of ['mouse', 'pen']) {
      fireEvent.pointerDown(opener('Card 1'), { ...FINGER, pointerType, clientX: 20, clientY: 20 });
      wait();
      expect(dragStore.current()).toBeNull();
      nothingMarked();
      fireEvent.pointerUp(document.body, { ...FINGER, pointerType });
    }
  });

  it('ignores a second finger during a drag', async () => {
    const server = await setup();
    pickUp('Card 1');
    moveOver(region('Planned'));
    const second = { pointerType: 'touch', pointerId: 2, isPrimary: false };
    fireEvent.pointerDown(opener('Card 2'), { ...second, clientX: 50, clientY: 50 });
    under = region('Blocked');
    fireEvent.pointerMove(document.body, { ...second, clientX: 60, clientY: 60 });
    fireEvent.pointerUp(document.body, { ...second, clientX: 60, clientY: 60 });
    expect(dragStore.current()?.key).toBe(key(1));
    expect(region('Planned')).toHaveAttribute('data-drop', 'over');
    expect(server.api.requests(MOVE)).toHaveLength(0);
    moveOver(region('Planned'));
    lift();
    await toasted(`${key(1)} moved to Planned`);
  });

  it('leaves a field inside a card alone', async () => {
    await setup();
    const field = document.createElement('input');
    card('Card 1').append(field);
    pressOn(field);
    wait();
    expect(dragStore.current()).toBeNull();
    nothingMarked();
  });

  it('leaves a card that is being edited alone', async () => {
    await setup();
    fireEvent.keyDown(opener('Card 1'), { key: 'F2' });
    const field = await screen.findByRole('textbox');
    pressOn(field);
    wait();
    expect(dragStore.current()).toBeNull();
    pressOn(field.closest('.db-card-open') ?? field);
    wait();
    expect(dragStore.current()).toBeNull();
  });
});

describe('a drag that ends without a drop', () => {
  it('sends nothing when lifted over the column the card came from', async () => {
    const server = await setup();
    pickUp('Card 1');
    moveOver(region('Backlog'));
    lift();
    nothingMarked();
    expect(server.api.requests(MOVE)).toHaveLength(0);
  });

  it('sends nothing when lifted over a column that does not take the card', async () => {
    const server = await setup();
    pickUp('Card 1');
    moveOver(region('Waiting'));
    lift();
    nothingMarked();
    expect(server.api.requests(MOVE)).toHaveLength(0);
  });

  it('sends nothing when no card of the selection fits the column', async () => {
    const waiting = { column: 'waiting' as const, dependsOpen: [key(3)], waiting: true };
    const server = await setup({ 1: waiting, 2: waiting });
    select('Card 1', 'Card 2');
    pickUp('Card 1');
    moveOver(region('In progress'));
    expect(region('In progress')).toHaveAttribute('data-drop', 'no');
    lift();
    nothingMarked();
    expect(server.api.requests(MOVE)).toHaveLength(0);
    expect(server.api.requests(`POST /api/v1/tickets/${key(2)}/move`)).toHaveLength(0);
    expect(document.querySelector('.toast-message')).toBeNull();
  });

  it('sends nothing when lifted over no column', async () => {
    const server = await setup();
    pickUp('Card 1');
    moveOver(document.body);
    lift();
    nothingMarked();
    expect(server.api.requests(MOVE)).toHaveLength(0);
  });

  it('sends nothing when the system cancels the touch', async () => {
    const server = await setup();
    pickUp('Card 1');
    moveOver(region('Planned'));
    fireEvent.pointerCancel(document.body, { ...FINGER });
    nothingMarked();
    expect(dragStore.current()).toBeNull();
    under = region('Planned');
    lift();
    expect(server.api.requests(MOVE)).toHaveLength(0);
  });

  it('sends nothing on Escape', async () => {
    const server = await setup();
    pickUp('Card 1');
    moveOver(region('Planned'));
    fireEvent.keyDown(document.body, { key: 'Escape' });
    nothingMarked();
    lift();
    expect(server.api.requests(MOVE)).toHaveLength(0);
  });

  it('lets go of the card when the board goes away', async () => {
    await setup();
    pickUp('Card 1');
    expect(dragStore.current()).not.toBeNull();
    cleanup();
    expect(dragStore.current()).toBeNull();
    expect(ghost()).toBeNull();
  });
});

describe('a card held by a run', () => {
  it('says which run holds it and does not drag', async () => {
    const server = await setup({}, 3, ({ api }) => {
      api.set('GET /api/v1/runs', () => json(200, { items: [runOn(1)] }));
    });
    await waitFor(() => {
      expect(card('Card 1')).toHaveAttribute('draggable', 'false');
    });
    pickUp('Card 1');
    await toasted(
      `Run "${key(1)} work" holds ${key(1)}; it cannot be dragged until that has ended`,
    );
    expect(dragStore.current()).toBeNull();
    nothingMarked();
    under = region('Planned');
    lift();
    expect(server.api.requests(MOVE)).toHaveLength(0);
  });

  it('says nothing for a tap', async () => {
    await setup({}, 3, ({ api }) => {
      api.set('GET /api/v1/runs', () => json(200, { items: [runOn(1)] }));
    });
    await waitFor(() => {
      expect(card('Card 1')).toHaveAttribute('draggable', 'false');
    });
    pressOn(opener('Card 1'));
    lift(20, 20);
    wait();
    expect(
      screen.queryByText(/cannot be dragged until/, { selector: '.toast-message' }),
    ).toBeNull();
  });
});

describe('what the browser would do with the same touch', () => {
  function event(type: string) {
    const made = new Event(type, { bubbles: true, cancelable: true });
    // what the card reads when a mouse starts a drag
    Object.defineProperty(made, 'dataTransfer', { value: { setData: vi.fn(), effectAllowed: '' } });
    return made;
  }

  it('is scrolling until the drag has begun', async () => {
    await setup();
    const board = boardNode();
    const before = event('touchmove');
    board.dispatchEvent(before);
    expect(before.defaultPrevented).toBe(false);
    pressOn(opener('Card 1'));
    const waiting = event('touchmove');
    board.dispatchEvent(waiting);
    expect(waiting.defaultPrevented).toBe(false);
    wait();
    const dragging = event('touchmove');
    board.dispatchEvent(dragging);
    expect(dragging.defaultPrevented).toBe(true);
    moveOver(region('Waiting'));
    lift();
    const after = event('touchmove');
    board.dispatchEvent(after);
    expect(after.defaultPrevented).toBe(false);
  });

  it('starts no native drag and no menu while the finger is on the card', async () => {
    await setup();
    const target = opener('Card 1');
    for (const type of ['dragstart', 'contextmenu']) {
      const free = event(type);
      target.dispatchEvent(free);
      expect(free.defaultPrevented).toBe(false);
    }
    // a mouse drag runs as before
    expect(dragStore.current()?.key).toBe(key(1));
    fireEvent.dragEnd(card('Card 1'));
    expect(dragStore.current()).toBeNull();
    pressOn(target);
    for (const type of ['dragstart', 'contextmenu']) {
      const waiting = event(type);
      target.dispatchEvent(waiting);
      expect(waiting.defaultPrevented).toBe(true);
    }
    // the card does not start its own drag for the browser's
    expect(dragStore.current()).toBeNull();
    wait();
    for (const type of ['dragstart', 'contextmenu']) {
      const dragging = event(type);
      target.dispatchEvent(dragging);
      expect(dragging.defaultPrevented).toBe(true);
    }
    moveOver(region('Waiting'));
    lift();
    for (const type of ['dragstart', 'contextmenu']) {
      const free = event(type);
      target.dispatchEvent(free);
      expect(free.defaultPrevented).toBe(false);
    }
    fireEvent.dragEnd(card('Card 1'));
  });

  it('starts nothing while the finger scrolls', async () => {
    await setup();
    const target = opener('Card 1');
    pressOn(target, 20, 20);
    fireEvent.pointerMove(document.body, { ...FINGER, clientX: 20, clientY: 80 });
    const menu = event('contextmenu');
    target.dispatchEvent(menu);
    expect(menu.defaultPrevented).toBe(false);
  });
});
