import { useState } from 'react';
import { Link } from 'react-router';
import { Button } from '../../shared/ui/Button';
import type { Ticket } from '../tickets/queries';
import { AskQuestionDialog } from './AskQuestionDialog';
import { QUESTION_PARAM, QUESTION_TICKET_PARAM } from './params';
import './questions.css';

// Questions tab of a ticket: the open questions it waits for and asking a new one about it.
export function TicketQuestions({ ticket }: { ticket: Ticket }) {
  const [asking, setAsking] = useState(false);
  const open = ticket.openQuestions;
  const projectKey = ticket.key.split('-')[0] ?? '';
  return (
    <section className="db-ticket-questions" aria-label="Questions">
      <div className="actions">
        <Button
          type="button"
          className="small"
          onClick={() => {
            setAsking(true);
          }}
        >
          Ask a question
        </Button>
      </div>
      {open.length === 0 ? (
        <p className="muted">
          No open question. When a decision is missing, ask one; the ticket then waits for it.
        </p>
      ) : (
        <>
          <p className="muted">
            Waits for {open.length === 1 ? 'a question' : `${String(open.length)} questions`}: it
            cannot start or finish until {open.length === 1 ? 'it is' : 'all are'} decided.
          </p>
          <ul className="qx-rel">
            {open.map((question) => (
              <li key={question.key}>
                <Link to={`/questions?${QUESTION_PARAM}=${question.key}`}>
                  <span className="card-id">{question.key}</span> {question.title}
                </Link>
              </li>
            ))}
          </ul>
        </>
      )}
      <Link className="muted" to={`/questions?${QUESTION_TICKET_PARAM}=${ticket.key}`}>
        All questions about {ticket.key}
      </Link>
      {asking && (
        <AskQuestionDialog
          projectId={ticket.projectId}
          projectKey={projectKey}
          ticketKey={ticket.key}
          onClose={() => {
            setAsking(false);
          }}
          onCreated={() => {
            setAsking(false);
          }}
        />
      )}
    </section>
  );
}
