import { useQuery } from '@tanstack/react-query';
import { Navigate, useParams } from 'react-router';
import type { BoardVisit } from '../board/BoardPage';
import { loadProblem } from '../board/messages';
import { ticketQuery } from '../tickets/queries';

const TICKET_KEY = /^[A-Z][A-Z0-9]*-\d+$/;
const QUESTION_KEY = /^[A-Z][A-Z0-9]*-Q\d+$/;

function Nowhere() {
  return (
    <div className="page">
      <div className="state empty">
        <h2>This link leads nowhere</h2>
        <p>
          Links look like <code className="mono">nullradix://ticket/ARC-0042</code> or{' '}
          <code className="mono">nullradix://question/ARC-Q0007</code>.
        </p>
      </div>
    </div>
  );
}

// The board of a ticket comes from the daemon; the link only knows the key.
function OpenTicket({ ticketKey }: { ticketKey: string }) {
  const { status, data, error } = useQuery(ticketQuery(ticketKey));
  if (status === 'pending') {
    return (
      <div className="page">
        <p className="muted">Opening {ticketKey}...</p>
      </div>
    );
  }
  if (status === 'error') {
    return (
      <div className="page">
        <p className="form-error" role="alert">
          {loadProblem(error)}
        </p>
      </div>
    );
  }
  // the board is only visited; the board chosen on the board page stays
  const visit: BoardVisit = { visitBoard: data.ticket.boardId };
  const query = new URLSearchParams({ ticket: ticketKey });
  return <Navigate to={`/board?${query.toString()}`} state={visit} replace />;
}

// Where `nullradix://ticket/KEY` and `nullradix://question/KEY` links of the desktop app lead.
export function OpenLinkPage() {
  const { kind, id = '' } = useParams();
  if (kind === 'ticket' && TICKET_KEY.test(id)) return <OpenTicket key={id} ticketKey={id} />;
  if (kind === 'question' && QUESTION_KEY.test(id)) {
    const query = new URLSearchParams({ question: id });
    return <Navigate to={`/questions?${query.toString()}`} replace />;
  }
  return <Nowhere />;
}
