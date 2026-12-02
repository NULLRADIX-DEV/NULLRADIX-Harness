import { useQuery } from '@tanstack/react-query';
import { boardsQuery } from '../boards/queries';
import type { MemoryScope } from './queries';

interface Scoped {
  scope: MemoryScope;
  projectKey?: string | null | undefined;
  boardId?: string | null | undefined;
}

// Names of the scope of entries: Global, a project key or project and board.
export function useScopeLabel(): (entry: Scoped) => string {
  const boards = useQuery(boardsQuery());
  return (entry) => {
    if (entry.scope === 'global') return 'Global';
    const project = entry.projectKey ?? 'Project';
    if (entry.scope === 'project') return project;
    const board = boards.data?.find((candidate) => candidate.id === entry.boardId);
    return `${project} / ${board?.name ?? 'board'}`;
  };
}

// The name of a board by id.
export function useBoardName(): (id: string) => string {
  const boards = useQuery(boardsQuery());
  return (id) => boards.data?.find((candidate) => candidate.id === id)?.name ?? 'board';
}
