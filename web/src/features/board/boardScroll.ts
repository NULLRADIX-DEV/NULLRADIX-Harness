import { COLUMNS } from '../tickets/labels';
import type { Column } from '../tickets/queries';

/** Where a column was scrolled: the card at its top and the pixels as a fallback. */
export interface ColumnScroll {
  key: string | null;
  top: number;
}

/** The sideways scroll of the column row and the vertical scroll of each column. */
export interface BoardScroll {
  left: number;
  columns: ColumnScrolls;
}

export type ColumnScrolls = Partial<Record<Column, ColumnScroll>>;

const KEY_MAX = 64;

export function scrollKey(boardId: string): string {
  return `nullradix-board-scroll-${boardId}`;
}

function isOffset(value: unknown): value is number {
  return typeof value === 'number' && Number.isFinite(value) && value >= 0;
}

function parseColumn(value: unknown): ColumnScroll | null {
  if (typeof value !== 'object' || value === null) return null;
  const { key, top } = value as Record<string, unknown>;
  if (!isOffset(top)) return null;
  if (key !== null && (typeof key !== 'string' || key.length > KEY_MAX)) return null;
  return { key, top };
}

function parse(raw: string): BoardScroll | null {
  const value: unknown = JSON.parse(raw);
  if (typeof value !== 'object' || value === null) return null;
  const { left, columns } = value as Record<string, unknown>;
  if (!isOffset(left) || typeof columns !== 'object' || columns === null) return null;
  const kept: ColumnScrolls = {};
  for (const column of COLUMNS) {
    const entry = parseColumn((columns as Record<string, unknown>)[column]);
    if (entry !== null) kept[column] = entry;
  }
  return { left, columns: kept };
}

/** The stored scroll of a board; null without a record, with junk or while storage is blocked. */
export function readBoardScroll(boardId: string): BoardScroll | null {
  try {
    const raw = window.localStorage.getItem(scrollKey(boardId));
    return raw === null ? null : parse(raw);
  } catch {
    return null;
  }
}

/** The columns with one entry set, or dropped for null. */
export function withColumn(
  columns: ColumnScrolls,
  column: Column,
  entry: ColumnScroll | null,
): ColumnScrolls {
  const next: ColumnScrolls = {};
  for (const each of COLUMNS) {
    const value = each === column ? entry : columns[each];
    if (value !== null && value !== undefined) next[each] = value;
  }
  return next;
}

function write(boardId: string, scroll: BoardScroll) {
  try {
    if (scroll.left === 0 && COLUMNS.every((column) => scroll.columns[column] === undefined)) {
      window.localStorage.removeItem(scrollKey(boardId));
    } else {
      window.localStorage.setItem(scrollKey(boardId), JSON.stringify(scroll));
    }
  } catch {
    // nothing to keep it in
  }
}

function current(boardId: string): BoardScroll {
  return readBoardScroll(boardId) ?? { left: 0, columns: {} };
}

/** Keeps where one column was scrolled; a column at the top is forgotten. */
export function saveColumnScroll(boardId: string, column: Column, entry: ColumnScroll) {
  const scroll = current(boardId);
  const top = Math.round(entry.top);
  const next = top > 0 ? { key: entry.key, top } : null;
  write(boardId, { left: scroll.left, columns: withColumn(scroll.columns, column, next) });
}

export function saveRowScroll(boardId: string, left: number) {
  const scroll = current(boardId);
  write(boardId, { left: Math.round(left), columns: scroll.columns });
}

// Where the cards of a column start to show: the bottom edge of its sticky head.
function floorOf(scroller: HTMLElement): number {
  const head = scroller.querySelector('.column-head');
  return head?.getBoundingClientRect().bottom ?? scroller.getBoundingClientRect().top;
}

/** The key of the first card of a column that reaches below its sticky head. */
export function anchorOf(scroller: HTMLElement): string | null {
  const floor = floorOf(scroller);
  for (const card of scroller.querySelectorAll<HTMLElement>('[data-key]')) {
    if (card.getBoundingClientRect().bottom > floor) return card.dataset['key'] ?? null;
  }
  return null;
}

/** Scrolls the column row sideways. */
export function scrollRow(row: HTMLElement, left: number) {
  row.scrollLeft = left;
}

/** Puts the stored card right below the sticky head, or scrolls to the stored pixels. */
export function scrollColumn(scroller: HTMLElement, entry: ColumnScroll) {
  const cards = scroller.querySelectorAll<HTMLElement>('[data-key]');
  const card = Array.from(cards).find((each) => each.dataset['key'] === entry.key);
  if (card === undefined) scroller.scrollTop = entry.top;
  else scroller.scrollTop += card.getBoundingClientRect().top - floorOf(scroller);
}
