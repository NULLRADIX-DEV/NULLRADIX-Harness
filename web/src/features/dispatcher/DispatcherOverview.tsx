import { useQuery } from '@tanstack/react-query';
import { useId, useState } from 'react';
import { Link } from 'react-router';
import type { components } from '../../shared/api/client';
import { problemMessage } from '../../shared/api/problemMessage';
import { Button } from '../../shared/ui/Button';
import { FormError } from '../../shared/ui/FormError';
import { Modal } from '../board/Modal';
import { DispatcherLog } from './DispatcherLog';
import { SuggestionsSection } from './SuggestionsSection';
import {
  dispatcherStatusQuery,
  usePauseDispatcher,
  useResumeDispatcher,
  useRunDispatcherPass,
  useSetDispatcherEnabled,
  type DispatcherStatus,
} from './statusQueries';
import './overview.css';

type RunLine = components['schemas']['DispatcherRunDto'];
type QueuedMerge = components['schemas']['QueuedMergeDto'];
type Readiness = components['schemas']['TicketReadinessDto'];
type PlanStep = components['schemas']['PlanStepDto'];

const KIND_LABELS: Record<RunLine['kind'], string> = {
  work: 'Work',
  merge: 'Merge',
  research: 'Research',
  plan: 'Planning',
};

const PHASE_LABELS: Partial<Record<QueuedMerge['phase'], string>> = {
  pending: 'Waiting for its turn',
  waiting: 'Waiting for the checkout',
  'conflict-session': 'Conflict session',
};

function clock(at: number): string {
  return new Date(at).toLocaleTimeString(undefined, { hour: '2-digit', minute: '2-digit' });
}

function ticketLink(key: string): string {
  return `/board?ticket=${encodeURIComponent(key)}`;
}

function subjectLink(run: RunLine): string | null {
  const key = run.subject ?? null;
  if (key === null) return null;
  return run.kind === 'research'
    ? `/questions?question=${encodeURIComponent(key)}`
    : ticketLink(key);
}

function branchText(merge: QueuedMerge): string {
  return merge.target ? `${merge.branch} -> ${merge.target}` : merge.branch;
}

function RunCard({ run, onLog }: { run: RunLine; onLog: (runId: string) => void }) {
  const link = subjectLink(run);
  const account = run.account ?? null;
  return (
    <li className="overview-card">
      <div className="overview-card-top">
        {link !== null ? (
          <Link className="overview-id" to={link}>
            {run.subject}
          </Link>
        ) : (
          <span className="overview-id">-</span>
        )}
        <span className={`overview-kind kind-${run.kind}`}>{KIND_LABELS[run.kind]}</span>
        {run.startedAt !== null && run.startedAt !== undefined && (
          <time className="overview-time" dateTime={new Date(run.startedAt).toISOString()}>
            {clock(run.startedAt)}
          </time>
        )}
      </div>
      <div className="overview-card-foot">
        <span title={`Profile ${run.profile}`}>
          {run.profile} - {run.model ?? 'default'}/{run.effort ?? 'default'}
          {account !== null ? ` - ${account}` : ''}
        </span>
        {run.unlocks > 0 && <span className="overview-frees">frees {String(run.unlocks)}</span>}
        <button
          type="button"
          className="link-btn"
          aria-label={`Log of ${run.subject ?? 'the run'}`}
          onClick={() => {
            onLog(run.id);
          }}
        >
          Log
        </button>
      </div>
    </li>
  );
}

function MergeCard({ merge }: { merge: QueuedMerge }) {
  return (
    <li className="overview-card">
      <div className="overview-card-top">
        {merge.ticket ? (
          <Link className="overview-id" to={ticketLink(merge.ticket)}>
            {merge.ticket}
          </Link>
        ) : (
          <span className="overview-id">-</span>
        )}
        <span className="overview-kind kind-merge">Merge</span>
      </div>
      <p className="overview-card-title">{PHASE_LABELS[merge.phase] ?? merge.phase}</p>
      <div className="overview-card-foot">
        <span className="overview-branch">{branchText(merge)}</span>
      </div>
    </li>
  );
}

function MergeQueue({ merges }: { merges: QueuedMerge[] }) {
  return (
    <section className="overview-queue" aria-labelledby="overview-queue-title">
      <h3 id="overview-queue-title">Merge queue</h3>
      <ul>
        {merges.map((merge) => (
          <li key={`${merge.branch}-${String(merge.queuedAt)}`}>
            {merge.ticket ? (
              <Link className="overview-id" to={ticketLink(merge.ticket)}>
                {merge.ticket}
              </Link>
            ) : (
              <span className="overview-id">-</span>
            )}
            <span>{PHASE_LABELS[merge.phase] ?? merge.phase}</span>
            <span className="overview-branch" title={merge.note ?? undefined}>
              {branchText(merge)}
            </span>
          </li>
        ))}
      </ul>
    </section>
  );
}

function StepItem({
  step,
  tickets,
  open,
  onToggle,
}: {
  step: PlanStep;
  tickets: Map<string, Readiness>;
  open: boolean;
  onToggle: () => void;
}) {
  const bodyId = useId();
  const rows = step.keys.flatMap((key) => {
    const row = tickets.get(key);
    return row ? [row] : [];
  });
  return (
    <li className={`overview-step${open ? ' open' : ''}`}>
      <button type="button" aria-expanded={open} aria-controls={bodyId} onClick={onToggle}>
        <span aria-hidden="true">{open ? 'v' : '>'}</span>
        <span className="overview-step-name">Step {String(step.number).padStart(2, '0')}</span>
        {step.next && <span className="overview-next">next</span>}
        {!open && (
          <span className="overview-step-preview">{rows.map((row) => row.title).join(' - ')}</span>
        )}
        <span className="overview-step-count">{`${String(rows.length)} ${rows.length === 1 ? 'ticket' : 'tickets'}`}</span>
      </button>
      {open && (
        <ul id={bodyId}>
          {rows.map((row) => (
            <li key={row.key}>
              <Link className="overview-id" to={ticketLink(row.key)}>
                {row.key}
              </Link>
              <span className="overview-step-title">
                {row.title}
                <span className={`overview-reason${row.ready ? ' ready' : ''}`}>{row.reason}</span>
              </span>
            </li>
          ))}
        </ul>
      )}
    </li>
  );
}

function Planned({ status }: { status: DispatcherStatus }) {
  const [open, setOpen] = useState<ReadonlySet<number>>(() => new Set([1]));
  const tickets = new Map(status.tickets.map((row) => [row.key, row]));
  const steps = status.steps;
  return (
    <aside className="overview-planned" aria-labelledby="overview-planned-title">
      <h3 id="overview-planned-title">Planned</h3>
      {status.tickets.length === 0 ? (
        <p className="muted">No planned tickets.</p>
      ) : (
        <>
          <p className="muted">
            {`${String(status.tickets.length)} ${status.tickets.length === 1 ? 'ticket' : 'tickets'} in ${String(steps.length)} ${steps.length === 1 ? 'step' : 'steps'}`}
          </p>
          <ol className="overview-steps">
            {steps.map((step) => (
              <StepItem
                key={step.number}
                step={step}
                tickets={tickets}
                open={open.has(step.number)}
                onToggle={() => {
                  const next = new Set(open);
                  if (!next.delete(step.number)) next.add(step.number);
                  setOpen(next);
                }}
              />
            ))}
          </ol>
        </>
      )}
    </aside>
  );
}

// The dispatcher at a glance: controls, workers, merges, planned steps, log and suggestions.
export function DispatcherOverview({ onClose }: { onClose: () => void }) {
  const titleId = useId();
  const status = useQuery(dispatcherStatusQuery());
  const setEnabled = useSetDispatcherEnabled();
  const pause = usePauseDispatcher();
  const resume = useResumeDispatcher();
  const runPass = useRunDispatcherPass();
  const [log, setLog] = useState<{ runId: string | null } | null>(null);
  const data = status.data;
  const actions = [setEnabled, pause, resume, runPass];
  const busy = actions.some((action) => action.isPending);
  const actionError = actions.find((action) => action.isError)?.error;
  const mergeRuns = new Set(
    data?.runs.filter((run) => run.kind === 'merge').map((run) => run.subject) ?? [],
  );
  const sessionMerges =
    data?.merges.filter(
      (merge) => merge.phase === 'conflict-session' && !mergeRuns.has(merge.ticket ?? null),
    ) ?? [];
  const queued = data?.merges.filter((merge) => merge.phase !== 'conflict-session') ?? [];

  return (
    <>
      <Modal
        labelledBy={titleId}
        onEscape={onClose}
        onSubmit={(event) => {
          event.preventDefault();
        }}
        className="panel dispatcher-dialog dispatcher-overview"
      >
        <header className="dispatcher-dialog-head">
          <h2 id={titleId}>Dispatcher</h2>
          {data && <span className={`overview-state is-${data.state}`}>{data.message}</span>}
          {data && data.accountPauses.length > 0 && (
            <span className="muted" title="Accounts at their usage limit; the others keep working">
              {data.accountPauses
                .map((pause) => `${pause.account} paused until ${clock(pause.pausedUntil)}`)
                .join(' - ')}
            </span>
          )}
          {data?.lastPassAt !== null && data?.lastPassAt !== undefined && (
            <span className="muted">checked {clock(data.lastPassAt)}</span>
          )}
          <div className="overview-tools">
            {data && (
              <>
                <Button
                  variant="primary"
                  disabled={busy}
                  onClick={() => {
                    runPass.mutate();
                  }}
                >
                  Run pass now
                </Button>
                {data.state === 'paused' ? (
                  <Button
                    disabled={busy}
                    onClick={() => {
                      resume.mutate();
                    }}
                  >
                    Resume
                  </Button>
                ) : (
                  <Button
                    disabled={busy}
                    onClick={() => {
                      pause.mutate();
                    }}
                  >
                    Pause 1 h
                  </Button>
                )}
                <Button
                  disabled={busy}
                  onClick={() => {
                    setEnabled.mutate(!data.enabled);
                  }}
                >
                  {data.enabled ? 'Disable' : 'Enable'}
                </Button>
              </>
            )}
            <Link className="btn" to="/settings#dispatcher" onClick={onClose}>
              Settings
            </Link>
            <Button variant="ghost" onClick={onClose}>
              Close
            </Button>
          </div>
        </header>
        {status.isPending && <p className="muted">Loading...</p>}
        <FormError
          message={problemMessage(status.error, {}, 'The dispatcher state could not be loaded.')}
        />
        <FormError message={problemMessage(actionError, {}, 'The dispatcher request failed.')} />
        {data && (
          <div className="overview-body">
            <div className="overview-main">
              <div className="overview-stats">
                <span>
                  Working <strong>{`${String(data.active)}/${String(data.wip)}`}</strong>
                </span>
                {data.planning > 0 && (
                  <span>
                    Planning <strong>{String(data.planning)}</strong>
                  </span>
                )}
                <button
                  type="button"
                  className="link-btn"
                  onClick={() => {
                    setLog({ runId: null });
                  }}
                >
                  Show the log
                </button>
              </div>
              {data.runs.length === 0 && sessionMerges.length === 0 ? (
                <p className="muted">No workers running.</p>
              ) : (
                <ul className="overview-cards" aria-label="Running workers">
                  {data.runs.map((run) => (
                    <RunCard
                      key={run.id}
                      run={run}
                      onLog={(runId) => {
                        setLog({ runId });
                      }}
                    />
                  ))}
                  {sessionMerges.map((merge) => (
                    <MergeCard key={`${merge.branch}-${String(merge.queuedAt)}`} merge={merge} />
                  ))}
                </ul>
              )}
              {queued.length > 0 && <MergeQueue merges={queued} />}
              {data.lastErrors.length > 0 && (
                <section className="overview-errors" aria-labelledby="overview-errors-title">
                  <h3 id="overview-errors-title">Errors of the last pass</h3>
                  <ul>
                    {[...new Set(data.lastErrors)].map((error) => (
                      <li key={error}>{error}</li>
                    ))}
                  </ul>
                </section>
              )}
              <SuggestionsSection />
            </div>
            <Planned status={data} />
          </div>
        )}
      </Modal>
      {log && (
        <DispatcherLog
          runId={log.runId}
          onClose={() => {
            setLog(null);
          }}
        />
      )}
    </>
  );
}
