import { useQuery } from '@tanstack/react-query';
import { useEffect, useId, useRef, useState, type KeyboardEvent } from 'react';
import { problemMessage } from '../../shared/api/problemMessage';
import { Badge, type BadgeTone } from '../../shared/ui/Badge';
import { Button } from '../../shared/ui/Button';
import { FieldError, FormError } from '../../shared/ui/FormError';
import { formatCost, formatTokens } from '../runs/format';
import { centsOf, tokensOf } from '../teamTemplates/draft';
import { FormDialog } from '../settings/FormDialog';
import { tokensText, usdText } from '../costs/budgetForm';
import '../costs/budgets.css';
import {
  CONFLICT_MESSAGE,
  PROBLEM_TEXT,
  STATE_LABELS,
  isOver,
  needsPerson,
  roleLabel,
} from './labels';
import {
  teamQuery,
  usePostTeamMessage,
  useResumeTeam,
  useStopTeam,
  useTeamMessages,
  type Team,
  type TeamMessage,
} from './queries';
import './teams.css';

const TIME = new Intl.DateTimeFormat(undefined, { hour: '2-digit', minute: '2-digit' });
const DAY_TIME = new Intl.DateTimeFormat(undefined, { dateStyle: 'medium', timeStyle: 'short' });
const BODY_MAX = 8000;
const KIND_LABELS = { chat: 'Chat', finding: 'Finding', report: 'Report', status: 'Status' };
const PART_LABELS: Record<Team['parts'][number]['state'], string> = {
  waiting: 'Waiting',
  building: 'Building',
  built: 'Built',
  merged: 'Merged',
  failed: 'Failed',
};
const MESSAGES = { ...PROBLEM_TEXT, 'version-conflict': CONFLICT_MESSAGE };
const VERDICTS = { pass: 'Passed', changes: 'Changes requested', 'failed-checks': 'Checks failed' };
const PART_TONES: Record<Team['parts'][number]['state'], BadgeTone> = {
  waiting: 'neutral',
  building: 'accent',
  built: 'ok',
  merged: 'ok',
  failed: 'blocked',
};

function stateTone(state: Team['state']): BadgeTone {
  if (needsPerson(state)) return 'blocked';
  if (state === 'passed') return 'ok';
  return state === 'stopped' ? 'neutral' : 'accent';
}

// Drafts of the channel box by ticket, so a tab switch keeps what was typed.
const drafts = new Map<string, string>();

export function clearTeamDrafts(): void {
  drafts.clear();
}

// The team of a ticket: its state, spend, parts, members, rounds and channel.
export function TeamTab({ ticketKey }: { ticketKey: string }) {
  const { data: team, error } = useQuery(teamQuery(ticketKey));
  const failed = error ? problemMessage(error, MESSAGES, 'Could not load the team.') : null;
  if (!team) {
    return failed ? <FormError message={failed} /> : <p className="muted">Loading the team...</p>;
  }
  return (
    <div className="team-tab">
      <FormError message={failed} />
      <Status team={team} ticketKey={ticketKey} />
      <Parts team={team} />
      <Members team={team} />
      <Rounds team={team} />
      <Chat ticketKey={ticketKey} members={team.members} />
    </div>
  );
}

function Status({ team, ticketKey }: { team: Team; ticketKey: string }) {
  const [dialog, setDialog] = useState<'stop' | 'budget' | null>(null);
  const resume = useResumeTeam(ticketKey);
  const [extraError, setExtraError] = useState<string | null>(null);
  const waiting = needsPerson(team.state);
  const head = useRef<HTMLDivElement>(null);
  const refocus = useRef(false);
  // the button that was used may go away: the focus moves to the state
  useEffect(() => {
    if (!refocus.current) return;
    refocus.current = false;
    head.current?.focus();
  });
  function done() {
    refocus.current = true;
  }

  function moreRound() {
    setExtraError(null);
    resume.mutate(
      { version: team.version, extraRound: true },
      {
        onSuccess: done,
        onError: (error) => {
          setExtraError(problemMessage(error, MESSAGES, 'Could not start another round.'));
        },
      },
    );
  }

  return (
    <div>
      <div className="team-status" ref={head} tabIndex={-1} role="group" aria-label="Team status">
        <Badge tone={stateTone(team.state)}>{STATE_LABELS[team.state]}</Badge>
        <span className="muted">{`Round ${String(team.round)} of ${String(team.maxRounds)}`}</span>
      </div>
      {team.holdReason && waiting && <p className="team-hold">{team.holdReason}</p>}
      <Meters team={team} />
      {!isOver(team.state) && (
        <div className="team-actions">
          {waiting && (
            <>
              <Button type="button" disabled={resume.isPending} onClick={moreRound}>
                One more round
              </Button>
              <Button
                type="button"
                disabled={resume.isPending}
                onClick={() => {
                  setDialog('budget');
                }}
              >
                Raise budget
              </Button>
            </>
          )}
          <Button
            type="button"
            variant="danger"
            onClick={() => {
              setDialog('stop');
            }}
          >
            Stop
          </Button>
        </div>
      )}
      <FormError message={extraError} />
      {dialog === 'stop' && (
        <StopDialog
          team={team}
          ticketKey={ticketKey}
          onDone={done}
          onClose={() => {
            setDialog(null);
          }}
        />
      )}
      {dialog === 'budget' && (
        <BudgetDialog
          team={team}
          ticketKey={ticketKey}
          onDone={done}
          onClose={() => {
            setDialog(null);
          }}
        />
      )}
    </div>
  );
}

// Spend against each budget the team has; none without one.
function Meters({ team }: { team: Team }) {
  const cents = team.budgetCents;
  const tokens = team.budgetTokens;
  if (cents == null && tokens == null) return null;
  return (
    <div className="team-meters">
      {cents != null && (
        <Meter
          label="Cost budget"
          used={team.spentCents}
          limit={cents}
          text={`${formatCost(team.spentCents / 100)} of ${formatCost(cents / 100)}`}
        />
      )}
      {tokens != null && (
        <Meter
          label="Token budget"
          used={team.spentTokens}
          limit={tokens}
          text={`${formatTokens(team.spentTokens)} of ${formatTokens(tokens)}`}
        />
      )}
    </div>
  );
}

function Meter({
  label,
  used,
  limit,
  text,
}: {
  label: string;
  used: number;
  limit: number;
  text: string;
}) {
  const percent = limit > 0 ? Math.round((used / limit) * 100) : 100;
  const level = percent >= 100 ? ' is-reached' : percent >= 80 ? ' is-warning' : '';
  return (
    <div className="team-meter">
      <span>{label}</span>
      <div
        className={`budget-bar${level}`}
        role="progressbar"
        aria-label={label}
        aria-valuemin={0}
        aria-valuemax={100}
        aria-valuenow={Math.min(percent, 100)}
        aria-valuetext={text}
      >
        <span style={{ width: `${String(Math.min(percent, 100))}%` }} />
      </div>
      <span>{text}</span>
    </div>
  );
}

function StopDialog({
  team,
  ticketKey,
  onDone,
  onClose,
}: {
  team: Team;
  ticketKey: string;
  onDone: () => void;
  onClose: () => void;
}) {
  const stop = useStopTeam(ticketKey);
  const message = problemMessage(stop.error, MESSAGES, 'Could not stop the team.');
  return (
    <FormDialog
      title="Stop the team?"
      hint="The member runs end and the team does not go on. The ticket goes back to Planned and keeps its branch."
      submitLabel="Stop team"
      danger
      ready
      pending={stop.isPending}
      onSubmit={() => {
        stop.mutate(team.version, {
          onSuccess: () => {
            onDone();
            onClose();
          },
        });
      }}
      onClose={onClose}
    >
      <FormError message={message} />
    </FormDialog>
  );
}

function BudgetDialog({
  team,
  ticketKey,
  onDone,
  onClose,
}: {
  team: Team;
  ticketKey: string;
  onDone: () => void;
  onClose: () => void;
}) {
  const id = useId();
  const resume = useResumeTeam(ticketKey);
  const [first] = useState({
    usd: usdText(team.budgetCents == null ? null : team.budgetCents / 100),
    tokens: tokensText(team.budgetTokens),
  });
  const [usd, setUsd] = useState(first.usd);
  const [tokens, setTokens] = useState(first.tokens);
  const cents = centsOf(usd);
  const count = tokensOf(tokens);
  const bad = cents.kind === 'bad' ? cents.message : undefined;
  const badTokens = count.kind === 'bad' ? count.message : undefined;
  const ready =
    bad === undefined &&
    badTokens === undefined &&
    (cents.kind === 'value' || count.kind === 'value');
  const message = problemMessage(resume.error, MESSAGES, 'Could not raise the budget.');

  return (
    <FormDialog
      title="Raise the budget"
      hint="A field left empty keeps its current budget. The team goes on once the new limit is above what it spent."
      submitLabel="Raise and resume"
      ready={ready}
      pending={resume.isPending}
      dirty={usd !== first.usd || tokens !== first.tokens}
      onSubmit={() => {
        resume.mutate(
          {
            version: team.version,
            ...(cents.kind === 'value' ? { budgetCents: cents.value } : {}),
            ...(count.kind === 'value' ? { budgetTokens: count.value } : {}),
          },
          {
            onSuccess: () => {
              onDone();
              onClose();
            },
          },
        );
      }}
      onClose={onClose}
    >
      <label className="field">
        <span>Cost budget in dollars</span>
        <input
          aria-label="Cost budget in dollars"
          inputMode="decimal"
          value={usd}
          placeholder="None"
          autoComplete="off"
          autoFocus
          {...(bad === undefined
            ? {}
            : { 'aria-invalid': true as const, 'aria-describedby': `${id}-usd` })}
          onChange={(event) => {
            setUsd(event.target.value);
          }}
        />
      </label>
      <FieldError id={`${id}-usd`} message={bad} />
      {team.budgetTokens != null && (
        <>
          <label className="field">
            <span>Token budget</span>
            <input
              aria-label="Token budget"
              inputMode="numeric"
              value={tokens}
              autoComplete="off"
              {...(badTokens === undefined
                ? {}
                : { 'aria-invalid': true as const, 'aria-describedby': `${id}-tokens` })}
              onChange={(event) => {
                setTokens(event.target.value);
              }}
            />
          </label>
          <FieldError id={`${id}-tokens`} message={badTokens} />
        </>
      )}
      <FormError message={message} />
    </FormDialog>
  );
}

function Parts({ team }: { team: Team }) {
  if (team.parts.length === 0) return null;
  return (
    <div>
      <h3>Parts</h3>
      <ol className="team-list" aria-label="Parts">
        {team.parts.map((part) => (
          <li key={`${String(part.round)}-${String(part.position)}`}>
            <strong>{`${String(part.position + 1)}. ${part.title}`}</strong>
            <Badge size="sm" tone={PART_TONES[part.state]}>
              {PART_LABELS[part.state]}
            </Badge>
            {part.branch && <code>{part.branch}</code>}
            {part.attempts > 0 && (
              <span className="muted">{`${String(part.attempts)} attempt${part.attempts === 1 ? '' : 's'}`}</span>
            )}
          </li>
        ))}
      </ol>
    </div>
  );
}

function Members({ team }: { team: Team }) {
  if (team.members.length === 0) return null;
  const rounds = [...new Set(team.members.map((member) => member.round))].sort((a, b) => a - b);
  return (
    <div>
      <h3>Members</h3>
      {rounds.map((round) => (
        <div key={round}>
          <p className="muted">{`Round ${String(round)}`}</p>
          <ul className="team-list" aria-label={`Members of round ${String(round)}`}>
            {team.members
              .filter((member) => member.round === round)
              .map((member) => (
                <li key={member.runId}>
                  <span>{roleLabel(member)}</span>
                  <Badge size="sm" tone={member.settledAt == null ? 'accent' : 'neutral'}>
                    {member.settledAt == null ? 'Working' : 'Done'}
                  </Badge>
                </li>
              ))}
          </ul>
        </div>
      ))}
    </div>
  );
}

function Rounds({ team }: { team: Team }) {
  const done = team.rounds.filter((round) => round.verdict != null);
  if (done.length === 0) return null;
  return (
    <div>
      <h3>Rounds</h3>
      <ol className="team-list" aria-label="Round history">
        {done.map((round) => (
          <li key={round.round}>
            <span>{`Round ${String(round.round)}`}</span>
            {round.verdict && (
              <Badge size="sm" tone={round.verdict === 'pass' ? 'ok' : 'blocked'}>
                {VERDICTS[round.verdict]}
              </Badge>
            )}
            {round.tip && <code>{round.tip.slice(0, 8)}</code>}
          </li>
        ))}
      </ol>
    </div>
  );
}

const ROLE_NAMES = { orchestrator: 'Orchestrator', builder: 'Builder', reviewer: 'Reviewer' };

// The name of an author: the seat of the member run when known.
function author(message: TeamMessage, members: Team['members']): string {
  if (message.authorKind === 'person') return 'You';
  if (message.authorKind === 'system') return 'Team';
  const seat = members.find((member) => member.runId === message.runId);
  if (seat) return roleLabel(seat);
  return message.role ? ROLE_NAMES[message.role] : 'Member';
}

function addressee(message: TeamMessage): string | null {
  if (!message.toRole) return null;
  const slot = message.toSlot == null ? '' : ` ${String(message.toSlot + 1)}`;
  return `to ${ROLE_NAMES[message.toRole]}${slot}`;
}

function when(at: number): string {
  return new Date(at).toDateString() === new Date().toDateString()
    ? TIME.format(at)
    : DAY_TIME.format(at);
}

function Chat({ ticketKey, members }: { ticketKey: string; members: Team['members'] }) {
  const { data: messages = [] } = useTeamMessages(ticketKey);
  const post = usePostTeamMessage(ticketKey);
  const [body, setBody] = useState(drafts.get(ticketKey) ?? '');
  const empty = body.trim() === '';
  const label = useId();

  function send() {
    if (empty || post.isPending) return;
    post.mutate(
      { body },
      {
        onSuccess: () => {
          drafts.delete(ticketKey);
          setBody('');
        },
      },
    );
  }

  function onKeyDown(event: KeyboardEvent<HTMLTextAreaElement>) {
    if (event.key !== 'Enter' || !(event.ctrlKey || event.metaKey)) return;
    event.preventDefault();
    send();
  }

  const failed = problemMessage(post.error, MESSAGES, 'Could not send the message.');
  return (
    <div className="team-chat">
      <h3 id={label}>Channel</h3>
      {messages.length === 0 && <p className="muted">No messages yet.</p>}
      <div role="log" aria-labelledby={label}>
        {messages.length > 0 && (
          <ol className="team-messages">
            {messages.map((message) => {
              const to = addressee(message);
              return (
                <li
                  key={message.id}
                  className={`team-message${message.authorKind === 'person' ? ' from-person' : ''}`}
                >
                  <div className="team-message-head">
                    <strong>{author(message, members)}</strong>
                    {to && <span className="muted">{to}</span>}
                    {message.kind !== 'chat' && (
                      <Badge size="sm" tone={message.kind === 'finding' ? 'waiting' : 'neutral'}>
                        {KIND_LABELS[message.kind]}
                      </Badge>
                    )}
                    <time className="muted" dateTime={new Date(message.createdAt).toISOString()}>
                      {when(message.createdAt)}
                    </time>
                  </div>
                  <p className="team-message-body">{message.body}</p>
                </li>
              );
            })}
          </ol>
        )}
      </div>
      <div className="db-composer-box">
        <textarea
          aria-label="Message to the team"
          rows={3}
          maxLength={BODY_MAX}
          placeholder="Write to the team"
          value={body}
          onChange={(event) => {
            setBody(event.target.value);
            drafts.set(ticketKey, event.target.value);
          }}
          onKeyDown={onKeyDown}
        />
        <div className="db-composer-actions">
          <Button type="button" variant="primary" disabled={empty || post.isPending} onClick={send}>
            Send
          </Button>
        </div>
      </div>
      <FormError message={failed} />
    </div>
  );
}
