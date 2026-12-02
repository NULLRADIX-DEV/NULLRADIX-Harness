import { useQuery } from '@tanstack/react-query';
import { inboxQuery } from '../../features/inbox/queries';
import { proposedQuery } from '../../features/memory/queries';
import type { NavItem } from './navigation';

export const COUNT_CAP = 99;

export function formatCount(count: number): string {
  return count > COUNT_CAP ? `${String(COUNT_CAP)}+` : String(count);
}

type Inbox = Awaited<ReturnType<NonNullable<ReturnType<typeof inboxQuery>['queryFn']>>>;

const totalOf = (inbox: Inbox): number => inbox.total;
const questionsOf = (inbox: Inbox): number => inbox.counts.question;

// Waiting entries behind a nav item: inbox and questions from one live request, proposals of memory.
export function useNavCount(id: NavItem['id']): number {
  const counted = id === 'inbox' || id === 'questions';
  const count = useQuery({
    ...inboxQuery(null),
    enabled: counted,
    select: id === 'inbox' ? totalOf : questionsOf,
  });
  const proposed = useQuery({ ...proposedQuery(), enabled: id === 'memory' });
  if (id === 'memory') return proposed.data ?? 0;
  return counted ? (count.data ?? 0) : 0;
}
