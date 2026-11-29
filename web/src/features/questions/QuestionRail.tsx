import { useState, type SubmitEvent } from 'react';
import { Link } from 'react-router';
import { problemMessage, type ProblemMessages } from '../../shared/api/problemMessage';
import { Button } from '../../shared/ui/Button';
import { FormError } from '../../shared/ui/FormError';
import { TICKET_PARAM } from '../board/BoardPage';
import { COLUMN_LABELS } from '../tickets/labels';
import { useSetQuestionDependencies, useSetQuestionTickets, type QuestionDetail } from './queries';

function noop() {
  // nothing to clear
}

export const QUESTION_KEY = /^[A-Za-z][A-Za-z0-9]*-Q\d+$/;

const MESSAGES: ProblemMessages = {
  'version-conflict': 'This question changed in the meantime. It is up to date now; try again.',
  'question-ticket-unknown': 'This ticket does not exist.',
  'question-ticket-other-project': 'A question is only about tickets of its own project.',
  'ticket-id-invalid': 'Write a ticket key such as ARC-0007.',
  'reference-invalid': 'Write a question or ticket key such as ARC-Q0002 or ARC-0007.',
  'dependency-unknown': 'This question or ticket does not exist.',
  'dependency-self': 'A question cannot wait for itself.',
  'decision-needs-person': 'Only a person lets a ticket go from an open question.',
};

function AddField({
  label,
  placeholder,
  busy,
  onAdd,
}: {
  label: string;
  placeholder: string;
  busy: boolean;
  onAdd: (key: string, done: () => void) => void;
}) {
  const [value, setValue] = useState('');
  const key = value.trim().toUpperCase();
  function submit(event: SubmitEvent<HTMLFormElement>) {
    event.preventDefault();
    if (key === '' || busy) return;
    onAdd(key, () => {
      setValue('');
    });
  }
  return (
    <form className="qx-add" onSubmit={submit}>
      <input
        className="mono"
        aria-label={label}
        placeholder={placeholder}
        value={value}
        autoComplete="off"
        spellCheck={false}
        onChange={(event) => {
          setValue(event.target.value);
        }}
      />
      <Button type="submit" className="small" disabled={busy || key === ''}>
        Add
      </Button>
    </form>
  );
}

function RemoveButton({
  target,
  busy,
  onClick,
}: {
  target: string;
  busy: boolean;
  onClick: () => void;
}) {
  return (
    <button
      type="button"
      className="icon-btn qx-remove"
      aria-label={`Remove ${target}`}
      title={`Remove ${target}`}
      disabled={busy}
      onClick={onClick}
    >
      &times;
    </button>
  );
}

// Tickets and dependencies of the question beside it, folded to a narrow strip when closed.
export function QuestionRail({
  detail,
  open,
  onToggle,
}: {
  detail: QuestionDetail;
  open: boolean;
  onToggle: () => void;
}) {
  const question = detail.question;
  const isOpen = question.state === 'open';
  const tickets = useSetQuestionTickets();
  const depends = useSetQuestionDependencies();
  const busy = tickets.isPending || depends.isPending;
  const waiting = new Set(question.waitingOn.map((entry) => entry.key));
  const ticketKeys = question.tickets.map((ticket) => ticket.key);
  const error = problemMessage(
    tickets.error ?? depends.error,
    MESSAGES,
    'Could not change the question.',
  );
  const base = { key: question.key, version: question.version };
  const held = isOpen ? question.tickets.length : 0;

  function setTickets(keys: string[], done: () => void = noop) {
    depends.reset();
    tickets.mutate({ ...base, keys }, { onSuccess: done });
  }

  function setDepends(keys: string[], done: () => void = noop) {
    tickets.reset();
    depends.mutate({ ...base, keys }, { onSuccess: done });
  }

  if (!open) {
    const hint = held === 1 ? '1 ticket waits' : held > 1 ? `${String(held)} tickets wait` : '';
    return (
      <aside className="qx-rail closed" aria-label="Links and details">
        <button
          type="button"
          className="qx-rail-toggle"
          aria-expanded="false"
          aria-label={`Show links and details${hint === '' ? '' : `, ${hint}`}`}
          title="Show links and details"
          onClick={onToggle}
        >
          <span aria-hidden="true">&lsaquo;</span>
          <span className="qx-vertical">Links</span>
          {held > 0 && <span className="badge waiting">{held}</span>}
        </button>
      </aside>
    );
  }

  return (
    <aside className="qx-rail" aria-label="Links and details">
      <button type="button" className="qx-rail-toggle" aria-expanded="true" onClick={onToggle}>
        Hide links and details <span aria-hidden="true">&rsaquo;</span>
      </button>
      <section className="qx-rail-section" aria-label="Tickets">
        <h3>{isOpen ? 'Waiting tickets' : 'Tickets'}</h3>
        {question.tickets.length === 0 ? (
          <p className="muted">{isOpen ? 'None; no ticket waits for this question.' : 'None.'}</p>
        ) : (
          <ul className="qx-rel">
            {question.tickets.map((ticket) => (
              <li key={ticket.key}>
                <Link to={`/board?${TICKET_PARAM}=${ticket.key}`}>
                  <span className="card-id">{ticket.key}</span> {ticket.title}
                </Link>
                <span className="muted">{isOpen ? 'waits' : COLUMN_LABELS[ticket.status]}</span>
                <RemoveButton
                  target={ticket.key}
                  busy={busy}
                  onClick={() => {
                    setTickets(ticketKeys.filter((key) => key !== ticket.key));
                  }}
                />
              </li>
            ))}
          </ul>
        )}
        <AddField
          label="Add a ticket"
          placeholder={`${question.key.split('-')[0] ?? ''}-0007`}
          busy={busy}
          onAdd={(key, done) => {
            if (!ticketKeys.includes(key)) setTickets([...ticketKeys, key], done);
            else done();
          }}
        />
      </section>
      <section className="qx-rail-section" aria-label="Depends on">
        <h3>Depends on</h3>
        {question.dependsOn.length === 0 ? (
          <p className="muted">{isOpen ? 'Nothing; it can be decided.' : 'Nothing.'}</p>
        ) : (
          <ul className="qx-rel">
            {question.dependsOn.map((target) => (
              <li key={target}>
                {QUESTION_KEY.test(target) ? (
                  <Link to={`/questions?question=${target}`} className="card-id">
                    {target}
                  </Link>
                ) : (
                  <Link to={`/board?${TICKET_PARAM}=${target}`} className="card-id">
                    {target}
                  </Link>
                )}
                {waiting.has(target) && <span className="muted">still open</span>}
                <RemoveButton
                  target={target}
                  busy={busy}
                  onClick={() => {
                    setDepends(question.dependsOn.filter((key) => key !== target));
                  }}
                />
              </li>
            ))}
          </ul>
        )}
        <AddField
          label="Add a dependency"
          placeholder="Question or ticket"
          busy={busy}
          onAdd={(key, done) => {
            if (!question.dependsOn.includes(key)) setDepends([...question.dependsOn, key], done);
            else done();
          }}
        />
      </section>
      <FormError message={error} />
    </aside>
  );
}
