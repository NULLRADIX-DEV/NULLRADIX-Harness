import { useQuery } from '@tanstack/react-query';
import { Navigate } from 'react-router';
import { interfaceQuery } from '../../shared/lib/interfaceSettings';
import { boardsQuery } from '../boards/queries';

// The first visit of a new install starts with the guide; anyone else lands on the board.
export function SetupRedirect() {
  const settings = useQuery(interfaceQuery());
  const boards = useQuery(boardsQuery());
  // no flash of the wrong page while either answer is on its way
  if (settings.isPending || boards.isPending) return null;
  const firstStart = settings.data?.setupDismissed === false && boards.data?.length === 0;
  return <Navigate to={firstStart ? '/setup' : '/board'} replace />;
}
