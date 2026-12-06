import { act, cleanup, fireEvent, waitFor, within } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { layOut } from '../../test/boardLayout';
import { key, opener, region, setupBoard as setup } from '../../test/boardView';
import {
  FINGER,
  boardNode,
  hitTest,
  installHitTest,
  lift,
  moveTo,
  pickUp,
  pressOn,
  removeHitTest,
  toasted,
} from '../../test/touchDrag';
import { dragStore } from './dragStore';
import { MAX_STEP_PX } from './edgeScroll';
import { WINDOWED_FROM } from './BoardColumns';

const MOVE = `POST /api/v1/tickets/${key(1)}/move`;
const BOARD = { width: 400, height: 600, room: 600 };
const COLUMN = { width: 240, height: 500, room: 1400 };

beforeEach(() => {
  vi.useFakeTimers({
    shouldAdvanceTime: true,
    toFake: ['requestAnimationFrame', 'cancelAnimationFrame', 'setTimeout', 'clearTimeout'],
  });
  installHitTest();
});

afterEach(() => {
  removeHitTest();
  vi.restoreAllMocks();
  vi.useRealTimers();
});

// jsdom lays nothing out: gives an element a size and a scroll position that stops at its ends.
function scrollable(
  element: HTMLElement,
  size: { width: number; height: number; room: number },
  axis: 'x' | 'y',
) {
  let left = 0;
  let top = 0;
  const clamp = (value: number) => Math.min(Math.max(value, 0), size.room);
  const sizes = {
    clientWidth: size.width,
    clientHeight: size.height,
    scrollWidth: size.width + (axis === 'x' ? size.room : 0),
    scrollHeight: size.height + (axis === 'y' ? size.room : 0),
  };
  for (const [name, value] of Object.entries(sizes)) {
    Object.defineProperty(element, name, { configurable: true, value });
  }
  Object.defineProperty(element, 'scrollLeft', {
    configurable: true,
    get: () => left,
    set: (value: number) => {
      left = axis === 'x' ? clamp(value) : 0;
    },
  });
  Object.defineProperty(element, 'scrollTop', {
    configurable: true,
    get: () => top,
    set: (value: number) => {
      top = axis === 'y' ? clamp(value) : 0;
    },
  });
  element.getBoundingClientRect = () => new DOMRect(0, 0, size.width, size.height);
  return element;
}

function frames(count: number) {
  for (let frame = 0; frame < count; frame += 1) {
    act(() => {
      vi.advanceTimersToNextFrame();
    });
  }
}

describe('a touch drag at the edge of the board', () => {
  it('scrolls the board toward the edge the finger rests at and stops where it ends', async () => {
    await setup();
    const board = scrollable(boardNode(), BOARD, 'x');
    pickUp('Card 1');
    moveTo(BOARD.width, 300);
    frames(3);
    expect(board.scrollLeft).toBe(3 * MAX_STEP_PX);

    // the finger rests, so no move event comes; the board keeps going to its end
    frames(40);
    expect(board.scrollLeft).toBe(BOARD.room);
    const request = vi.spyOn(window, 'requestAnimationFrame');
    frames(3);
    expect(request).not.toHaveBeenCalled();
    expect(board.scrollLeft).toBe(BOARD.room);
  });

  it('stops at once when the finger leaves the zone and starts again when it returns', async () => {
    await setup();
    const board = scrollable(boardNode(), BOARD, 'x');
    pickUp('Card 1');
    moveTo(BOARD.width, 300);
    frames(2);
    moveTo(BOARD.width / 2, 300);
    frames(1);
    const stopped = board.scrollLeft;
    frames(4);
    expect(board.scrollLeft).toBe(stopped);

    moveTo(0, 300);
    frames(2);
    expect(board.scrollLeft).toBe(stopped - 2 * MAX_STEP_PX);
  });

  it('starts scrolling when the card is picked up with the finger already at the edge', async () => {
    await setup();
    const board = scrollable(boardNode(), BOARD, 'x');
    pickUp('Card 1', BOARD.width, 300);
    frames(2);
    expect(board.scrollLeft).toBe(2 * MAX_STEP_PX);
  });

  it('scrolls slower the shallower the finger is in the zone', async () => {
    await setup();
    const board = scrollable(boardNode(), BOARD, 'x');
    pickUp('Card 1');
    moveTo(BOARD.width - 40, 300);
    frames(1);
    expect(board.scrollLeft).toBeGreaterThan(0);
    expect(board.scrollLeft).toBeLessThan(MAX_STEP_PX);
  });

  it('hit tests again after a scroll, so a drop lands in the column now under the finger', async () => {
    const server = await setup();
    const board = scrollable(boardNode(), BOARD, 'x');
    const backlog = region('Backlog');
    const planned = region('Planned');
    hitTest(() => (board.scrollLeft < 100 ? backlog : planned));
    pickUp('Card 1');
    moveTo(BOARD.width, 300);
    expect(planned).toHaveAttribute('data-drop', 'ok');
    frames(6);
    expect(board.scrollLeft).toBeGreaterThanOrEqual(100);
    expect(planned).toHaveAttribute('data-drop', 'over');

    lift(BOARD.width, 300);
    await toasted(`${key(1)} moved to Planned`);
    const sent = await Promise.all(server.api.requests(MOVE).map((request) => request.json()));
    expect(sent).toMatchObject([{ status: 'planned' }]);
    expect(sent).toHaveLength(1);
  });

  it('scrolls the column under the finger near its bottom, also when the board fits', async () => {
    await setup();
    const board = scrollable(boardNode(), { ...BOARD, room: 0 }, 'x');
    const backlog = scrollable(region('Backlog'), COLUMN, 'y');
    hitTest(backlog);
    pickUp('Card 1');
    moveTo(BOARD.width - 1, COLUMN.height);
    frames(3);
    expect(backlog.scrollTop).toBe(3 * MAX_STEP_PX);
    expect(board.scrollLeft).toBe(0);

    moveTo(BOARD.width - 1, 0);
    frames(1);
    expect(backlog.scrollTop).toBe(2 * MAX_STEP_PX);
  });

  it('does not scroll while the finger is still waiting for the hold', async () => {
    await setup();
    const board = scrollable(boardNode(), BOARD, 'x');
    const request = vi.spyOn(window, 'requestAnimationFrame');
    pressOn(opener('Card 1'));
    moveTo(BOARD.width, 300);
    frames(2);
    expect(request).not.toHaveBeenCalled();
    expect(board.scrollLeft).toBe(0);
  });
});

describe('how the drag marks the board while it scrolls', () => {
  it('sets data-pointer-drag while it is active and removes it after a drop and a cancel', async () => {
    await setup();
    const board = scrollable(boardNode(), BOARD, 'x');
    expect(board).not.toHaveAttribute('data-pointer-drag');
    pickUp('Card 1');
    expect(board).toHaveAttribute('data-pointer-drag');
    hitTest(region('Waiting'));
    lift();
    expect(board).not.toHaveAttribute('data-pointer-drag');

    pickUp('Card 1');
    expect(board).toHaveAttribute('data-pointer-drag');
    fireEvent.pointerCancel(document.body, FINGER);
    expect(board).not.toHaveAttribute('data-pointer-drag');
  });

  it('asks for no frame once the drop is done', async () => {
    await setup();
    const board = scrollable(boardNode(), BOARD, 'x');
    pickUp('Card 1');
    moveTo(BOARD.width, 300);
    frames(2);
    const scrolled = board.scrollLeft;
    const request = vi.spyOn(window, 'requestAnimationFrame');
    const cancel = vi.spyOn(window, 'cancelAnimationFrame');
    hitTest(region('Waiting'));
    lift(BOARD.width, 300);
    expect(cancel).toHaveBeenCalledTimes(1);
    frames(4);
    expect(board.scrollLeft).toBe(scrolled);
    expect(request).not.toHaveBeenCalled();
    expect(dragStore.current()).toBeNull();
  });

  it('asks for no frame once the system cancels the touch', async () => {
    await setup();
    const board = scrollable(boardNode(), BOARD, 'x');
    pickUp('Card 1');
    moveTo(BOARD.width, 300);
    frames(1);
    const stopped = board.scrollLeft;
    fireEvent.pointerCancel(document.body, FINGER);
    frames(3);
    expect(board.scrollLeft).toBe(stopped);
  });

  it('asks for no frame after Escape', async () => {
    await setup();
    const board = scrollable(boardNode(), BOARD, 'x');
    pickUp('Card 1');
    moveTo(BOARD.width, 300);
    fireEvent.keyDown(document.body, { key: 'Escape' });
    frames(3);
    expect(board.scrollLeft).toBe(0);
  });

  it('asks for no frame once the board goes away', async () => {
    await setup();
    pickUp('Card 1');
    moveTo(BOARD.width, 300);
    const cancel = vi.spyOn(window, 'cancelAnimationFrame');
    cleanup();
    expect(cancel).toHaveBeenCalledTimes(1);
  });
});

describe('a long column that unmounts the card being dragged', () => {
  it('keeps the drag and still drops the card', async () => {
    layOut();
    const server = await setup({}, WINDOWED_FROM + 20);
    const backlog = scrollable(region('Backlog'), { ...COLUMN, room: 4000 }, 'y');
    const planned = region('Planned');
    hitTest(backlog);
    pickUp('Card 1');
    moveTo(BOARD.width / 2, COLUMN.height);
    frames(200);
    // a browser tells the list about its scroll by itself; jsdom needs the event
    act(() => {
      fireEvent.scroll(backlog);
    });
    await waitFor(() => {
      expect(within(backlog).queryByText('Card 1')).toBeNull();
    });
    expect(dragStore.current()?.key).toBe(key(1));

    hitTest(planned);
    lift();
    await toasted(`${key(1)} moved to Planned`);
    expect(server.api.requests(MOVE)).toHaveLength(1);
    await waitFor(() => {
      expect(within(planned).getByText('Card 1')).toBeInTheDocument();
    });
  });
});
