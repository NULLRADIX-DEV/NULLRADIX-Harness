import type { Board } from '../boards/queries';

export const BOARD_STORAGE_KEY = 'nullradix-board';

// The local storage, or null where even reaching it fails.
export function localBoardStorage(): Storage | null {
  try {
    return window.localStorage;
  } catch {
    return null;
  }
}

export function readBoardChoice(storage: Pick<Storage, 'getItem'>): string | null {
  try {
    return storage.getItem(BOARD_STORAGE_KEY);
  } catch {
    return null;
  }
}

// False when the storage is blocked; the choice then lasts only for this visit.
export function saveBoardChoice(storage: Pick<Storage, 'setItem'>, boardId: string): boolean {
  try {
    storage.setItem(BOARD_STORAGE_KEY, boardId);
    return true;
  } catch {
    return false;
  }
}

export function pickBoard(boards: readonly Board[], choice: string | null): Board | undefined {
  return boards.find((board) => board.id === choice) ?? boards[0];
}

export interface ChoiceProject {
  key: string;
  name: string;
}

export interface ProjectMatch {
  project: ChoiceProject;
  // The boards the query leaves.
  boards: Board[];
  // All boards the project has.
  total: number;
}

// The known projects in their order, then any project only a board names, which goes by its key.
export function choiceProjects(
  known: readonly ChoiceProject[],
  boards: readonly Board[],
): ChoiceProject[] {
  const projects = known.map(({ key, name }) => ({ key, name }));
  const seen = new Set(projects.map((project) => project.key));
  for (const board of boards) {
    if (seen.has(board.projectKey)) continue;
    seen.add(board.projectKey);
    projects.push({ key: board.projectKey, name: board.projectKey });
  }
  return projects;
}

function boardsByProject(boards: readonly Board[]): Map<string, Board[]> {
  const byKey = new Map<string, Board[]>();
  for (const board of boards) {
    const own = byKey.get(board.projectKey);
    if (own) own.push(board);
    else byKey.set(board.projectKey, [board]);
  }
  return byKey;
}

// A project matching by key or name keeps all boards; else the boards matching by name or owner.
export function matchBoards(
  projects: readonly ChoiceProject[],
  boards: readonly Board[],
  query: string,
): ProjectMatch[] {
  const needle = query.trim().toLowerCase();
  const byKey = boardsByProject(boards);
  const holds = (text: string) => text.toLowerCase().includes(needle);
  const matches: ProjectMatch[] = [];
  for (const project of projects) {
    const own = byKey.get(project.key) ?? [];
    if (needle === '' || holds(project.key) || holds(project.name)) {
      matches.push({ project, boards: own, total: own.length });
      continue;
    }
    const hits = own.filter((board) => holds(board.name) || holds(board.ownerName));
    if (hits.length > 0) matches.push({ project, boards: hits, total: own.length });
  }
  return matches;
}
