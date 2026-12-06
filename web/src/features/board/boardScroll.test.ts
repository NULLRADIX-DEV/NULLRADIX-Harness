import { afterEach, describe, expect, it, vi } from 'vitest';
import {
  anchorOf,
  readBoardScroll,
  saveColumnScroll,
  saveRowScroll,
  scrollColumn,
  scrollKey,
} from './boardScroll';

const BOARD = '0190a0b0-0000-7000-8000-0000000000b1';
const KEY = scrollKey(BOARD);

afterEach(() => {
  window.localStorage.clear();
  vi.restoreAllMocks();
});

function stored(raw: string) {
  window.localStorage.setItem(KEY, raw);
  return readBoardScroll(BOARD);
}

function record() {
  return JSON.parse(window.localStorage.getItem(KEY) ?? 'null') as unknown;
}

describe('the scroll of a board in the storage', () => {
  it('keeps one key per board', () => {
    expect(scrollKey('abc')).toBe('nullradix-board-scroll-abc');
  });

  it('reads the row, the columns and their anchors', () => {
    expect(stored('{"left":240,"columns":{"planned":{"key":"ARC-0007","top":700}}}')).toEqual({
      left: 240,
      columns: { planned: { key: 'ARC-0007', top: 700 } },
    });
  });

  it('reads an anchorless column as pixels only', () => {
    expect(stored('{"left":0,"columns":{"backlog":{"key":null,"top":90}}}')?.columns).toEqual({
      backlog: { key: null, top: 90 },
    });
  });

  it('drops unknown columns and columns with bad entries', () => {
    const raw = JSON.stringify({
      left: 0,
      columns: {
        sideways: { key: 'ARC-1', top: 10 },
        backlog: { key: 'ARC-1', top: -1 },
        planned: { key: 'ARC-1', top: '10' },
        blocked: { key: 7, top: 10 },
        waiting: { key: 'K'.repeat(65), top: 10 },
        done: { key: 'ARC-1' },
        'in-progress': { key: 'K'.repeat(64), top: 10 },
      },
    });
    expect(stored(raw)?.columns).toEqual({ 'in-progress': { key: 'K'.repeat(64), top: 10 } });
  });

  it.each([
    'junk',
    '',
    'null',
    '[]',
    '12',
    '{}',
    '{"left":-1,"columns":{}}',
    '{"left":"3","columns":{}}',
    '{"left":0}',
    '{"left":0,"columns":null}',
    '{"left":0,"columns":7}',
  ])('reads %j as no record', (raw) => {
    expect(stored(raw)).toBeNull();
  });

  it('reads no record without a key', () => {
    expect(readBoardScroll(BOARD)).toBeNull();
  });
});

describe('saving the scroll of a board', () => {
  it('merges the columns and the row into one record', () => {
    saveColumnScroll(BOARD, 'planned', { key: 'ARC-0007', top: 700 });
    saveColumnScroll(BOARD, 'backlog', { key: null, top: 90 });
    saveRowScroll(BOARD, 240);
    expect(record()).toEqual({
      left: 240,
      columns: {
        backlog: { key: null, top: 90 },
        planned: { key: 'ARC-0007', top: 700 },
      },
    });
    saveColumnScroll(BOARD, 'planned', { key: 'ARC-0009', top: 900.4 });
    expect(readBoardScroll(BOARD)).toEqual({
      left: 240,
      columns: { backlog: { key: null, top: 90 }, planned: { key: 'ARC-0009', top: 900 } },
    });
  });

  it('forgets a column that is back at the top', () => {
    saveColumnScroll(BOARD, 'planned', { key: 'ARC-0007', top: 700 });
    saveColumnScroll(BOARD, 'backlog', { key: 'ARC-0001', top: 50 });
    saveColumnScroll(BOARD, 'planned', { key: 'ARC-0001', top: 0 });
    expect(readBoardScroll(BOARD)?.columns).toEqual({ backlog: { key: 'ARC-0001', top: 50 } });
  });

  it('removes the key once nothing is scrolled', () => {
    saveColumnScroll(BOARD, 'planned', { key: 'ARC-0007', top: 700 });
    saveRowScroll(BOARD, 0);
    expect(window.localStorage.getItem(KEY)).not.toBeNull();
    saveColumnScroll(BOARD, 'planned', { key: null, top: 0 });
    expect(window.localStorage.getItem(KEY)).toBeNull();
  });

  it('keeps a row that is scrolled without any column', () => {
    saveRowScroll(BOARD, 120.6);
    expect(record()).toEqual({ left: 121, columns: {} });
  });

  it('replaces a junk record', () => {
    window.localStorage.setItem(KEY, 'junk');
    saveRowScroll(BOARD, 10);
    expect(record()).toEqual({ left: 10, columns: {} });
  });

  it('keeps the boards apart', () => {
    saveRowScroll(BOARD, 10);
    expect(window.localStorage.getItem(scrollKey('other'))).toBeNull();
  });

  it('swallows a storage that throws', () => {
    vi.spyOn(Storage.prototype, 'getItem').mockImplementation(() => {
      throw new DOMException('blocked', 'SecurityError');
    });
    vi.spyOn(Storage.prototype, 'setItem').mockImplementation(() => {
      throw new DOMException('full', 'QuotaExceededError');
    });
    vi.spyOn(Storage.prototype, 'removeItem').mockImplementation(() => {
      throw new DOMException('blocked', 'SecurityError');
    });
    expect(readBoardScroll(BOARD)).toBeNull();
    expect(() => {
      saveColumnScroll(BOARD, 'planned', { key: 'ARC-0007', top: 700 });
      saveRowScroll(BOARD, 0);
    }).not.toThrow();
  });
});

// jsdom lays nothing out: the head ends at 40 px, the cards sit 100 px apart below it
function column(cards: readonly string[], scrollTop: number) {
  const scroller = document.createElement('section');
  scroller.scrollTop = scrollTop;
  const head = document.createElement('div');
  head.className = 'column-head';
  scroller.append(head);
  for (const card of cards) {
    const node = document.createElement('div');
    node.dataset['key'] = card;
    scroller.append(node);
  }
  vi.spyOn(Element.prototype, 'getBoundingClientRect').mockImplementation(function (this: Element) {
    if (this === scroller) return new DOMRect(0, 0, 300, 600);
    if (this === head) return new DOMRect(0, 0, 300, 40);
    const at = cards.indexOf((this as HTMLElement).dataset['key'] ?? '');
    return new DOMRect(0, 40 + at * 100 - scroller.scrollTop, 300, 90);
  });
  return scroller;
}

describe('the anchor of a column', () => {
  it('is the first card that reaches below the head', () => {
    expect(anchorOf(column(['ARC-1', 'ARC-2', 'ARC-3'], 0))).toBe('ARC-1');
    expect(anchorOf(column(['ARC-1', 'ARC-2', 'ARC-3'], 100))).toBe('ARC-2');
  });

  it('counts a card that is partly under the head', () => {
    expect(anchorOf(column(['ARC-1', 'ARC-2', 'ARC-3'], 80))).toBe('ARC-1');
    expect(anchorOf(column(['ARC-1', 'ARC-2', 'ARC-3'], 90))).toBe('ARC-2');
  });

  it('is null without a card', () => {
    expect(anchorOf(column([], 0))).toBeNull();
  });
});

describe('scrolling a column back', () => {
  it('puts the anchor card right below the head', () => {
    const scroller = column(['ARC-1', 'ARC-2', 'ARC-3'], 0);
    scrollColumn(scroller, { key: 'ARC-3', top: 12 });
    expect(scroller.scrollTop).toBe(200);
  });

  it('falls back to the pixels when the anchor card is not in the column', () => {
    const scroller = column(['ARC-1', 'ARC-2'], 0);
    scrollColumn(scroller, { key: 'ARC-9', top: 150 });
    expect(scroller.scrollTop).toBe(150);
  });

  it('falls back to the pixels without an anchor', () => {
    const scroller = column(['ARC-1', 'ARC-2'], 0);
    scrollColumn(scroller, { key: null, top: 60 });
    expect(scroller.scrollTop).toBe(60);
  });
});
