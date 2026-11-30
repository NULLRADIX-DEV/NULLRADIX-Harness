import { useQuery, useQueryClient } from '@tanstack/react-query';
import { useEffect, useId, useState } from 'react';
import { Link } from 'react-router';
import type { components } from '../../shared/api/client';
import { problemMessage } from '../../shared/api/problemMessage';
import { Button } from '../../shared/ui/Button';
import { FormError } from '../../shared/ui/FormError';
import { Modal } from '../board/Modal';
import { DispatcherLog } from './DispatcherLog';
import { dispatcherKeys } from './queries';
import { RunDialog } from './RunDialog';
import { nextEdgeDelay } from './statusEdge';
import { SuggestionsSection } from './SuggestionsSection';
import {
  dispatcherOverviewQuery,
  usePauseDispatcher,
  useResumeDispatcher,
  useRunDispatcherPass,
  useSetDispatcherEnabled,
  type DispatcherOverview as Overview,
} from './statusQueries';
import './overview.css';

type RunLine = components['schemas']['DispatcherRunDto'];
type Worker = components['schemas']['WorkerDto'];
type QueuedMerge = components['schemas']['QueuedMergeDto'];
type Readiness = components['schemas']['TicketReadinessDto'];
type PlanStep = components['schemas']['PlanStepDto'];
type AccountPause = components['schemas']['AccountPauseDto'];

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

const PAUSE_LABELS: Record<AccountPause['reason'], string> = {
  'usage-limit': 'usage limit',
  'auth-missing': 'login missing',
  manual: 'paused by hand',
};

const MAX_TIMER_MS = 2_147_483_647;
const EDGE_MARGIN_MS = 1000;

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

// The same text may come twice; its place among equal texts keeps the key stable.
function keyedErrors(errors: readonly string[]): { key: string; text: string }[] {
  const seen = new Map<string, number>();
  return errors.map((text) => {
    const count = seen.get(text) ?? 0;
    seen.set(text, count + 1);
    return { key: `${text}#${String(count)}`, text };
  });
}

// Pauses of accounts and of the research automation end by time alone: look again then.
function useRefetchWhenPausesEnd(data: Overview | undefined, boardId: string | null) {
  const queryClient = useQueryClient();
  const ends = [
    ...(data?.accountPauses.map((pause) => pause.pausedUntil) ?? []),
    data?.research.retryUntil ?? null,
  ].filter((end): end is number => end !== null);
  const first = ends.length > 0 ? Math.min(...ends) : null;
  useEffect(() => {
    const delay = nextEdgeDelay(new Date(), first, null);
    if (delay === null) return undefined;
    const timer = setTimeout(
      () => {
        void queryClient.invalidateQueries({ queryKey: dispatcherKeys.overview(boardId) });
      },
      Math.min(delay + EDGE_MARGIN_MS, MAX_TIMER_MS),
    );
    return () => {
      clearTimeout(timer);
    };
  }, [queryClient, first, boardId]);
}

function SubjectLink({ to, text, onLeave }: { to: string; text: string; onLeave: () => void }) {
  return (
    <Link className="overview-id" to={to} onClick={onLeave}>
      {text}
    </Link>
  );
}

function RunCard({
  worker,
  onShow,
  onLeave,
}: {
  worker: Worker;
  onShow: () => void;
  onLeave: () => void;
}) {
  const run = worker.run;
  const link = subjectLink(run);
  const account = worker.account ?? null;
  return (
    <li className="overview-card">
      <div className="overview-card-top">
        {link !== null && run.subject ? (
          <SubjectLink to={link} text={run.subject} onLeave={onLeave} />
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
      {worker.title && <p className="overview-card-title">{worker.title}</p>}
      <div className="overview-card-foot">
        <span title={`Profile ${run.profile}`}>
          {run.profile} - {run.model ?? 'default'}/{run.effort ?? 'default'}
          {account !== null ? ` - ${account}` : ''}
        </span>
        {worker.unlocks > 0 && (
          <span className="overview-frees">frees {String(worker.unlocks)}</span>
        )}
        {run.subject && (
          <button
            type="button"
            className="link-btn"
            aria-label={`Output of ${run.subject}`}
            onClick={onShow}
          >
            Output
          </button>
        )}
      </div>
    </li>
  );
}

function MergeCard({ merge, onLeave }: { merge: QueuedMerge; onLeave: () => void }) {
  return (
    <li className="overview-card">
      <div className="overview-card-top">
        {merge.ticket ? (
          <SubjectLink to={ticketLink(merge.ticket)} text={merge.ticket} onLeave={onLeave} />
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

type Checking = components['schemas']['CheckingDto'];

function Checks({ checks, onLeave }: { checks: Checking[]; onLeave: () => void }) {
  return (
    <section className="overview-queue" aria-labelledby="overview-checks-title">
      <h3 id="overview-checks-title">Checks before review</h3>
      <ul>
        {checks.map((check) => (
          <li key={check.ticket}>
            <SubjectLink to={ticketLink(check.ticket)} text={check.ticket} onLeave={onLeave} />
            <span>{`${String(check.steps)} ${check.steps === 1 ? 'check' : 'checks'}`}</span>
            <span>{`since ${clock(check.startedAt)}`}</span>
          </li>
        ))}
      </ul>
    </section>
  );
}

function MergeQueue({ merges, onLeave }: { merges: QueuedMerge[]; onLeave: () => void }) {
  return (
    <section className="overview-queue" aria-labelledby="overview-queue-title">
      <h3 id="overview-queue-title">Merge queue</h3>
      <ul>
        {merges.map((merge) => (
          <li key={merge.id}>
            {merge.ticket ? (
              <SubjectLink to={ticketLink(merge.ticket)} text={merge.ticket} onLeave={onLeave} />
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
  onLeave,
}: {
  step: PlanStep;
  tickets: Map<string, Readiness>;
  open: boolean;
  onToggle: () => void;
  onLeave: () => void;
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
              <SubjectLink to={ticketLink(row.key)} text={row.key} onLeave={onLeave} />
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

function Planned({ overview, onLeave }: { overview: Overview; onLeave: () => void }) {
  const [open, setOpen] = useState<ReadonlySet<number>>(() => new Set([1]));
  const planned = overview.status.tickets;
  const tickets = new Map(planned.map((row) => [row.key, row]));
  const steps = overview.steps;
  return (
    <aside className="overview-planned" aria-labelledby="overview-planned-title">
      <h3 id="overview-planned-title">Planned</h3>
      {overview.boardDispatches === false && (
        <p className="muted">The dispatcher does not take tickets of this board.</p>
      )}
      {planned.length === 0 ? (
        <p className="muted">No planned tickets.</p>
      ) : (
        <>
          <p className="muted">
            {`${String(planned.length)} ${planned.length === 1 ? 'ticket' : 'tickets'} in ${String(steps.length)} ${steps.length === 1 ? 'step' : 'steps'}`}
          </p>
          <ol className="overview-steps">
            {steps.map((step) => (
              <StepItem
                key={step.number}
                step={step}
                tickets={tickets}
                open={open.has(step.number)}
                onLeave={onLeave}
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

function ResearchStats({ research }: { research: Overview['research'] }) {
  return (
    <>
      <span>
        Research <strong>{`${String(research.active)}/${String(research.wip)}`}</strong>
      </span>
      <span>
        Automatic <strong>{research.auto ? 'on' : 'off'}</strong>
      </span>
      {research.auto && (
        <span>
          Today <strong>{`${String(research.today)}/${String(research.maxPerDay)}`}</strong>
        </span>
      )}
    </>
  );
}

// The dispatcher at a glance: controls, workers, merges, planned steps, log and suggestions.
export function DispatcherOverview({
  boardId = null,
  onClose,
}: {
  boardId?: string | null;
  onClose: () => void;
}) {
  const titleId = useId();
  const status = useQuery(dispatcherOverviewQuery(boardId));
  const setEnabled = useSetDispatcherEnabled();
  const pause = usePauseDispatcher();
  const resume = useResumeDispatcher();
  const runPass = useRunDispatcherPass();
  const [showLog, setShowLog] = useState(false);
  const [shown, setShown] = useState<{ run: RunLine; subject: string } | null>(null);
  const overview = status.data;
  const data = overview?.status;
  useRefetchWhenPausesEnd(overview, boardId);
  const actions = [setEnabled, pause, resume, runPass];
  const busy = actions.some((action) => action.isPending);
  const actionError = actions.find((action) => action.isError)?.error;
  const mergeRuns = new Set(
    data?.runs.filter((run) => run.kind === 'merge').map((run) => run.subject) ?? [],
  );
  const sessionMerges =
    overview?.merges.filter(
      (merge) => merge.phase === 'conflict-session' && !mergeRuns.has(merge.ticket ?? null),
    ) ?? [];
  const queued = overview?.merges.filter((merge) => merge.phase !== 'conflict-session') ?? [];
  const retryUntil = overview?.research.retryUntil ?? null;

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
        {overview && data && (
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
                <ResearchStats research={overview.research} />
                <button
                  type="button"
                  className="link-btn"
                  onClick={() => {
                    setShowLog(true);
                  }}
                >
                  Show the log
                </button>
              </div>
              {retryUntil !== null && (
                <p className="muted">
                  {`Research automation paused until ${clock(retryUntil)} after an error; the log says why.`}
                </p>
              )}
              {overview.accountPauses.length > 0 && (
                <ul className="overview-pauses" aria-label="Paused accounts">
                  {overview.accountPauses.map((pause) => (
                    <li key={pause.accountId}>
                      {`${pause.account}: ${PAUSE_LABELS[pause.reason]} until ${clock(pause.pausedUntil)}`}
                    </li>
                  ))}
                </ul>
              )}
              {overview.workers.length === 0 && sessionMerges.length === 0 ? (
                <p className="muted">No workers running.</p>
              ) : (
                <ul className="overview-cards" aria-label="Running workers">
                  {overview.workers.map((worker) => (
                    <RunCard
                      key={worker.run.id}
                      worker={worker}
                      onLeave={onClose}
                      onShow={() => {
                        const run = worker.run;
                        if (run.subject) setShown({ run, subject: run.subject });
                      }}
                    />
                  ))}
                  {sessionMerges.map((merge) => (
                    <MergeCard key={merge.id} merge={merge} onLeave={onClose} />
                  ))}
                </ul>
              )}
              {overview.checks.length > 0 && <Checks checks={overview.checks} onLeave={onClose} />}
              {queued.length > 0 && <MergeQueue merges={queued} onLeave={onClose} />}
              {data.lastErrors.length > 0 && (
                <section className="overview-errors" aria-labelledby="overview-errors-title">
                  <h3 id="overview-errors-title">Errors of the last pass</h3>
                  <ul>
                    {keyedErrors(data.lastErrors).map((error) => (
                      <li key={error.key}>{error.text}</li>
                    ))}
                  </ul>
                </section>
              )}
              <SuggestionsSection />
            </div>
            <Planned overview={overview} onLeave={onClose} />
          </div>
        )}
      </Modal>
      {showLog && (
        <DispatcherLog
          onClose={() => {
            setShowLog(false);
          }}
        />
      )}
      {shown && (
        <RunDialog
          run={shown.run}
          subject={shown.subject}
          onClose={() => {
            setShown(null);
          }}
        />
      )}
    </>
  );
}
