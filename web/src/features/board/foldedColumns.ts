import { useState } from 'react';
import type { Column } from '../tickets/queries';

// Columns that start folded away until a board remembers its own choice.
export const FOLDED_BY_DEFAULT: readonly Column[] = ['done', 'not-needed'];

export function foldKey(boardId: string): string {
  return `nullradix-folded-${boardId}`;
}

export function readFolded(boardId: string): ReadonlySet<Column> {
  try {
    const raw = window.localStorage.getItem(foldKey(boardId));
    if (raw === null) return new Set(FOLDED_BY_DEFAULT);
    const parsed: unknown = JSON.parse(raw);
    if (!Array.isArray(parsed)) return new Set(FOLDED_BY_DEFAULT);
    return new Set(parsed.filter((item): item is Column => typeof item === 'string'));
  } catch {
    return new Set(FOLDED_BY_DEFAULT);
  }
}

function saveFolded(boardId: string, folded: ReadonlySet<Column>) {
  try {
    window.localStorage.setItem(foldKey(boardId), JSON.stringify([...folded]));
  } catch {
    // nothing to keep it in
  }
}

// Folded columns of one board, kept in this browser; blocked storage keeps them for the visit.
export function useFoldedColumns(boardId: string): [ReadonlySet<Column>, (column: Column) => void] {
  const [state, setState] = useState(() => ({ boardId, folded: readFolded(boardId) }));
  let current = state;
  if (state.boardId !== boardId) {
    current = { boardId, folded: readFolded(boardId) };
    setState(current);
  }
  function toggle(column: Column) {
    // the write is idempotent, so a repeated call of the updater is harmless
    setState((before) => {
      const next = new Set(before.folded);
      if (!next.delete(column)) next.add(column);
      saveFolded(before.boardId, next);
      return { boardId: before.boardId, folded: next };
    });
  }
  return [current.folded, toggle];
}
