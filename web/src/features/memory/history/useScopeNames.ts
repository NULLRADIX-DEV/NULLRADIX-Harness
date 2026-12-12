import { useQuery } from '@tanstack/react-query';
import { boardsQuery } from '../../boards/queries';
import { projectsQuery } from '../../projects/queries';
import type { ScopeNames } from './diff';

// Names for the project and board ids of old scopes; one that is gone shows a plain word.
export function useScopeNames(): ScopeNames {
  const projects = useQuery(projectsQuery());
  const boards = useQuery(boardsQuery());
  return {
    project: (id) => projects.data?.find((candidate) => candidate.id === id)?.key ?? 'project',
    board: (id) => boards.data?.find((candidate) => candidate.id === id)?.name ?? 'board',
  };
}
