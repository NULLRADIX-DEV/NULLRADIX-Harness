import { useCallback, useLayoutEffect, useRef, useState } from 'react';
import { COLUMNS } from '../tickets/labels';
import type { Column } from '../tickets/queries';
import {
  readBoardScroll,
  scrollRow,
  withColumn,
  type ColumnScroll,
  type ColumnScrolls,
} from './boardScroll';

const TOP: ColumnScroll = { key: null, top: 0 };

/** Scrolls the row to where the board was left, once per board; `pending` holds the columns. */
export function useScrollRestore(
  boardId: string,
  row: HTMLElement | null,
): [pending: ColumnScrolls, done: (column: Column) => void] {
  const restored = useRef(false);
  const [pending, setPending] = useState<ColumnScrolls>({});
  useLayoutEffect(() => {
    restored.current = false;
  }, [boardId]);
  useLayoutEffect(() => {
    if (row === null || restored.current) return;
    restored.current = true;
    const scroll = readBoardScroll(boardId);
    scrollRow(row, scroll?.left ?? 0);
    setPending(
      Object.fromEntries(COLUMNS.map((column) => [column, scroll?.columns[column] ?? TOP])),
    );
  }, [row, boardId]);
  const done = useCallback((column: Column) => {
    setPending((before) => withColumn(before, column, null));
  }, []);
  return [pending, done];
}
