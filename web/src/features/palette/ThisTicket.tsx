import { useQuery } from '@tanstack/react-query';
import {
  createContext,
  use,
  useEffect,
  useMemo,
  useRef,
  type ReactNode,
  type RefObject,
} from 'react';
import { useLocation, useSearchParams } from 'react-router';
import { problemMessage } from '../../shared/api/problemMessage';
import { useToast } from '../../shared/ui/Toast';
import { useProblemToast } from '../../shared/ui/useProblemToast';
import { TICKET_PARAM } from '../board/BoardPage';
import { PLANNING_MESSAGES, ticketProblem } from '../board/messages';
import { useStartPlanning } from '../board/TicketPlanning';
import { useTicketActions } from '../board/useTicketActions';
import { ticketQuery, type Ticket } from '../tickets/queries';
import type { TicketAction } from './entries';
import { pageRecent, recordRecent } from './recents';

export interface ThisTicket {
  ticket: Ticket;
  run: (action: TicketAction) => Promise<void>;
}

type Runner = (action: TicketAction) => Promise<void>;

const ThisTicketContext = createContext<ThisTicket | null>(null);

// The ticket open in the panel, with the actions the palette runs on it; null with none open.
export function useThisTicket(): ThisTicket | null {
  return use(ThisTicketContext);
}

// Runs on the actions of the panel, so a move or priority toasts with Undo the same way.
function TicketRunner({
  ticket,
  runnerRef,
}: {
  ticket: Ticket;
  runnerRef: RefObject<Runner | null>;
}) {
  const pending = useRef<Promise<boolean> | null>(null);
  const actions = useTicketActions(ticket, pending, false);
  const startPlanning = useStartPlanning();
  const toast = useToast();
  const problemToast = useProblemToast();
  useEffect(() => {
    runnerRef.current = async (action) => {
      const { key } = ticket;
      if (action.type === 'move' || action.type === 'priority') {
        const done =
          action.type === 'move'
            ? await actions.move(action.status)
            : await actions.setPriority(action.priority);
        if (!done) {
          // a refused change keeps the earlier error
          const error = actions.lastFailure();
          const message = ticketProblem(error, ticket) ?? `Could not change ${key}.`;
          problemToast(message, error, { boardId: ticket.boardId });
        }
      } else if (action.type === 'copy') {
        try {
          await navigator.clipboard.writeText(key);
          toast({ message: `Copied ${key}` });
        } catch {
          toast({ message: `Could not copy ${key}.`, tone: 'danger' });
        }
      } else {
        try {
          await startPlanning.mutateAsync(key);
          toast({ message: `Planning of ${key} started` });
        } catch (error) {
          const message = problemMessage(error, PLANNING_MESSAGES, 'Could not start the planning.');
          problemToast(message ?? 'Could not start the planning.', error, {
            boardId: ticket.boardId,
          });
        }
      }
    };
  });
  return null;
}

// Keeps the ticket of `?ticket=` loaded, and the runner alive for the toasts of its changes.
export function ThisTicketProvider({ children }: { children: ReactNode }) {
  const [params] = useSearchParams();
  const key = params.get(TICKET_PARAM);
  const detail = useQuery({ ...ticketQuery(key ?? ''), enabled: key !== null });
  const ticket = key !== null && detail.data?.ticket.key === key ? detail.data.ticket : null;
  const runnerRef = useRef<Runner | null>(null);
  const value = useMemo<ThisTicket | null>(
    () =>
      ticket && {
        ticket,
        run: (action) => runnerRef.current?.(action) ?? Promise.resolve(),
      },
    [ticket],
  );
  return (
    <ThisTicketContext value={value}>
      {children}
      {ticket && <TicketRunner key={ticket.key} ticket={ticket} runnerRef={runnerRef} />}
    </ThisTicketContext>
  );
}

// Pages and tickets opened, for the palette to list first.
export function RecentTracker() {
  const { pathname } = useLocation();
  const opened = useThisTicket()?.ticket;
  useEffect(() => {
    const page = pageRecent(pathname);
    if (page) recordRecent(page);
  }, [pathname]);
  const key = opened?.key;
  const title = opened?.title;
  useEffect(() => {
    if (key !== undefined && title !== undefined) recordRecent({ kind: 'ticket', key, title });
  }, [key, title]);
  return null;
}
