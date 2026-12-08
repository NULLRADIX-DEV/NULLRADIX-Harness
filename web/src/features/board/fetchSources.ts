import type { Board } from '../boards/queries';

// The other boards of the project of this one, where tickets can come from.
export function fetchSources(board: Board, boards: readonly Board[]): Board[] {
  return boards.filter((other) => other.projectId === board.projectId && other.id !== board.id);
}
