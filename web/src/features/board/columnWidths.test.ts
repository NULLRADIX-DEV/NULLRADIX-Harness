import { afterEach, describe, expect, it, vi } from 'vitest';
import {
  COLUMN_MAX,
  COLUMN_MIN,
  columnTemplate,
  columnWidthsSetting,
  withWidth,
} from './columnWidths';

const KEY = 'nullradix-column-widths';
const FLEX = 'minmax(180px, 1fr)';

afterEach(() => {
  window.localStorage.clear();
  vi.restoreAllMocks();
});

function stored(raw: string): unknown {
  window.localStorage.setItem(KEY, raw);
  return columnWidthsSetting.get();
}

describe('column widths in the storage', () => {
  it('reads known columns with widths in range', () => {
    expect(stored(`{"backlog":300,"done":${String(COLUMN_MAX)}}`)).toEqual({
      backlog: 300,
      done: COLUMN_MAX,
    });
  });

  it('drops unknown columns', () => {
    expect(stored('{"backlog":300,"sideways":300}')).toEqual({ backlog: 300 });
  });

  it.each([
    ['below the minimum', `{"backlog":${String(COLUMN_MIN - 1)}}`],
    ['above the maximum', `{"backlog":${String(COLUMN_MAX + 1)}}`],
    ['fractional', '{"backlog":300.5}'],
    ['negative', '{"backlog":-300}'],
    ['a string', '{"backlog":"300"}'],
    ['null', '{"backlog":null}'],
  ])('drops a width that is %s', (_name, raw) => {
    expect(stored(raw)).toEqual({});
  });

  it.each(['junk', '[300]', '300', 'null', '"backlog"', ''])('reads %j as no widths', (raw) => {
    expect(stored(raw)).toEqual({});
  });

  it('removes the key for an empty record and keeps the widths otherwise', () => {
    columnWidthsSetting.set({ planned: 250 });
    expect(window.localStorage.getItem(KEY)).toBe('{"planned":250}');
    columnWidthsSetting.set({});
    expect(window.localStorage.getItem(KEY)).toBeNull();
  });
});

describe('columnTemplate', () => {
  it('has one track per column shown', () => {
    expect(columnTemplate({ done: 300 }, ['backlog', 'done'])).toBe(`${FLEX} 300px`);
    expect(columnTemplate({}, ['backlog', 'waiting', 'planned'])).toBe(
      Array(3).fill(FLEX).join(' '),
    );
  });

  it('keeps every column flexible without widths', () => {
    expect(columnTemplate({})).toBe(Array(8).fill(FLEX).join(' '));
  });

  it('puts a stored width at the place of its column', () => {
    expect(columnTemplate({ planned: 250, backlog: 300 })).toBe(
      ['300px', FLEX, FLEX, '250px', FLEX, FLEX, FLEX, FLEX].join(' '),
    );
  });
});

describe('withWidth', () => {
  it('sets one column without touching the others', () => {
    expect(withWidth({ backlog: 300 }, 'done', 220)).toEqual({ backlog: 300, done: 220 });
  });

  it('replaces the width of a column', () => {
    expect(withWidth({ backlog: 300 }, 'backlog', 320)).toEqual({ backlog: 320 });
  });

  it('removes the entry for null', () => {
    expect(withWidth({ backlog: 300, done: 220 }, 'backlog', null)).toEqual({ done: 220 });
  });
});
