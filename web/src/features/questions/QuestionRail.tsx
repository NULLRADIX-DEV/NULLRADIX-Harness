import { useState, type ReactNode, type SubmitEvent } from 'react';
import { Badge } from '../../shared/ui/Badge';
import { IconButton } from '../../shared/ui/IconButton';
import { Link } from 'react-router';
import { isVersionConflict } from '../../shared/api/errors';
import { Button } from '../../shared/ui/Button';
import { Combobox } from '../../shared/ui/Combobox';
import { ConflictChoice } from '../../shared/ui/ConflictChoice';
import { CopyCommand } from '../../shared/ui/CopyCommand';
import { FormError } from '../../shared/ui/FormError';
import { TICKET_PARAM } from '../board/BoardPage';
import { useKeyChoices, type Choices } from '../knownValues/queries';
import { COLUMN_LABELS } from '../tickets/labels';
import type { OriginKind } from './filter';
import { questionProblem } from './messages';
import { useSetQuestionDependencies, useSetQuestionTickets, type QuestionDetail } from './queries';

const QUESTION_KEY = /^[A-Za-z][A-Za-z0-9]*-Q\d+$/;

const WHEN = new Intl.DateTimeFormat(undefined, { dateStyle: 'medium', timeStyle: 'short' });

const ORIGIN_LABELS: Readonly<Record<OriginKind, string>> = {
  human: 'person',
  session: 'session',
  subagent: 'subagent',
  dispatcher: 'dispatcher',
  system: 'system',
};

type Target = 'tickets' | 'dependsOn';

// A list change on its way: which list and how it turns the list it meets.
interface Pending {
  target: Target;
  change: (keys: readonly string[]) => string[];
  done?: () => void;
}

// what went out, with the version it was based on
interface Sent extends Pending {
  version: number;
}

const PENDING_LABELS: Readonly<Record<Target, string>> = {
  tickets: 'Your change to the tickets',
  dependsOn: 'Your change to the dependencies',
};

function AddField({
  label,
  placeholder,
  busy,
  choices,
  onAdd,
}: {
  label: string;
  placeholder: string;
  busy: boolean;
  // Keys to offer, without those the list holds already.
  choices: Choices;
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
      <Combobox
        className="mono"
        aria-label={label}
        placeholder={placeholder}
        value={value}
        options={choices.options}
        hints={choices.hints}
        problem={choices.problem}
        marksNew={false}
        onChange={setValue}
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
    <IconButton
      icon="close"
      label={`Remove ${target}`}
      variant="ghost"
      disabled={busy}
      onClick={onClick}
    />
  );
}

function added(key: string) {
  return (keys: readonly string[]) => (keys.includes(key) ? [...keys] : [...keys, key]);
}

function removed(key: string) {
  return (keys: readonly string[]) => keys.filter((each) => each !== key);
}

// Tickets, dependencies and facts of the question beside it, folded to a narrow strip when closed.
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
  const [pending, setPending] = useState<Sent | null>(null);
  const busy = tickets.isPending || depends.isPending;
  const waiting = new Set(question.waitingOn.map((entry) => entry.key));
  const ticketKeys = question.tickets.map((ticket) => ticket.key);
  const projectTickets = useKeyChoices(question.projectId, ['tickets']);
  const projectKeys = useKeyChoices(question.projectId, ['questions', 'tickets']);
  const without = (choices: Choices, taken: readonly string[]): Choices => ({
    ...choices,
    options: choices.options?.filter((key) => !taken.includes(key)),
  });
  const held = isOpen ? question.tickets.length : 0;
  const decision = question.decision;

  function send(change: Pending, version: number) {
    const mutation = change.target === 'tickets' ? tickets : depends;
    (change.target === 'tickets' ? depends : tickets).reset();
    setPending({ ...change, version });
    const current = change.target === 'tickets' ? ticketKeys : question.dependsOn;
    mutation.mutate(
      { key: question.key, version, keys: change.change(current) },
      {
        onSuccess: () => {
          setPending(null);
          change.done?.();
        },
      },
    );
  }

  // the error of one list, or the choice when a newer version met it
  function outcome(target: Target, error: unknown, reset: () => void): ReactNode {
    if (pending?.target === target && isVersionConflict(error)) {
      return (
        <ConflictChoice
          label="Save conflict"
          message={`${question.key} changed in the meantime, for example by a new research. ${PENDING_LABELS[target]} is not saved yet.`}
          reloadLabel="Reload"
          busy={busy}
          loaded={question.version !== pending.version}
          onReload={() => {
            setPending(null);
            reset();
          }}
          onKeep={() => {
            send(pending, question.version);
          }}
        />
      );
    }
    return <FormError message={questionProblem(error, 'Could not change the question.')} />;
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
          {held > 0 && <Badge tone="waiting">{held}</Badge>}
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
        {question.tickets.length === 0 && (
          <p className="muted">{isOpen ? 'None; no ticket waits for this question.' : 'None.'}</p>
        )}
        {!isOpen && question.tickets.length > 0 && (
          <p className="muted">Released; they no longer wait.</p>
        )}
        {question.tickets.length > 0 && (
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
                    send({ target: 'tickets', change: removed(ticket.key) }, question.version);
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
          choices={without(projectTickets, ticketKeys)}
          onAdd={(key, done) => {
            send({ target: 'tickets', change: added(key), done }, question.version);
          }}
        />
        {outcome('tickets', tickets.error, tickets.reset)}
      </section>
      <section className="qx-rail-section" aria-label="Depends on">
        <h3>Depends on</h3>
        {question.dependsOn.length === 0 ? (
          <p className="muted">{isOpen ? 'Nothing; it can be decided.' : 'Nothing.'}</p>
        ) : (
          <ul className="qx-rel">
            {question.dependsOn.map((target) => (
              <li key={target}>
                <Link
                  to={
                    QUESTION_KEY.test(target)
                      ? `/questions?question=${target}`
                      : `/board?${TICKET_PARAM}=${target}`
                  }
                  className="card-id"
                >
                  {target}
                </Link>
                {waiting.has(target) && <span className="muted">still open</span>}
                <RemoveButton
                  target={target}
                  busy={busy}
                  onClick={() => {
                    send({ target: 'dependsOn', change: removed(target) }, question.version);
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
          choices={without(projectKeys, [question.key, ...question.dependsOn])}
          onAdd={(key, done) => {
            send({ target: 'dependsOn', change: added(key), done }, question.version);
          }}
        />
        {outcome('dependsOn', depends.error, depends.reset)}
      </section>
      {isOpen && (
        <section className="qx-rail-section" aria-label="Research">
          <h3>Research</h3>
          <p className="muted">Or research it in an own Claude session:</p>
          <CopyCommand command={`/nullradix:question ${question.key}`} />
        </section>
      )}
      <dl className="qx-facts">
        <dt>Origin</dt>
        <dd>
          {question.originName} ({ORIGIN_LABELS[question.originKind]})
          {question.originSession == null ? '' : `, session ${question.originSession}`}
        </dd>
        <dt>Asked</dt>
        <dd>{WHEN.format(question.createdAt)}</dd>
        {decision != null && (
          <>
            <dt>{question.state === 'discarded' ? 'Discarded' : 'Decided'}</dt>
            <dd>{WHEN.format(decision.at)}</dd>
          </>
        )}
      </dl>
    </aside>
  );
}
