import { useQuery } from '@tanstack/react-query';
import { inboxQuery } from '../../features/inbox/queries';
import type { NavItem } from './navigation';

export const COUNT_CAP = 99;

export function formatCount(count: number): string {
  return count > COUNT_CAP ? `${String(COUNT_CAP)}+` : String(count);
}

// Waiting entries behind a nav item, both from one live inbox request; 0 for the rest.
export function useNavCount(id: NavItem['id']): number {
  const inbox = useQuery({ ...inboxQuery(null), enabled: id === 'inbox' || id === 'questions' });
  if (id === 'inbox') return inbox.data?.total ?? 0;
  if (id === 'questions') return inbox.data?.counts.question ?? 0;
  return 0;
}
