import { useQuery } from '@tanstack/react-query';
import { pickBoard } from '../../features/board/boardChoice';
import { useBoardChoice } from '../../features/board/useBoardChoice';
import { boardsQuery } from '../../features/boards/queries';
import { countNewer, useSeen } from '../../features/docs/docsSeen';
import { docsQuery } from '../../features/docs/queries';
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

// Documents of the chosen board newer than the docs page last saw; read on a change or on focus.
function useNewDocs(enabled: boolean): number {
  const boards = useQuery({ ...boardsQuery(), enabled });
  const board = pickBoard(boards.data ?? [], useBoardChoice());
  const docs = useQuery({
    ...docsQuery(board?.projectId ?? '', board?.id ?? ''),
    enabled: enabled && board !== undefined,
    refetchOnWindowFocus: true,
  });
  const seen = useSeen(board?.id ?? null);
  return countNewer(docs.data?.items ?? [], seen);
}

// Waiting entries behind a nav item: inbox, questions, memory proposals, new documents.
export function useNavCount(id: NavItem['id']): number {
  const counted = id === 'inbox' || id === 'questions';
  const count = useQuery({
    ...inboxQuery(null),
    enabled: counted,
    select: id === 'inbox' ? totalOf : questionsOf,
  });
  const proposed = useQuery({ ...proposedQuery(), enabled: id === 'memory' });
  const newDocs = useNewDocs(id === 'docs');
  if (id === 'docs') return newDocs;
  if (id === 'memory') return proposed.data ?? 0;
  return counted ? (count.data ?? 0) : 0;
}
