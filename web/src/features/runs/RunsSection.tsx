import { useQuery } from '@tanstack/react-query';
import { useCallback, useEffect, useId, useRef, useState } from 'react';
import { Link, useLocation, type To } from 'react-router';
import { problemMessage } from '../../shared/api/problemMessage';
import { useNow } from '../../shared/lib/useNow';
import { FormError } from '../../shared/ui/FormError';
import { STATUS_LABELS, formatStart, runDuration } from './format';
import { roleLabel } from '../teams/labels';
import { Badge } from '../../shared/ui/Badge';
import { RunLines } from './RunLines';
import { isActive, runsQuery, useCancelRun, useRunOutput, type Run } from './queries';
import { Button } from '../../shared/ui/Button';
import { Panel } from '../../shared/ui/Panel';
import { Segmented } from '../../shared/ui/Segmented';
import { RunTimeline } from './timeline/RunTimeline';

export const FINISHED_MESSAGE = 'This run has already finished.';
export const GONE_MESSAGE = 'This run no longer exists.';
export const RUNS_SECTION_ID = 'dashboard-runs';

const MESSAGES = {
  'run-finished': FINISHED_MESSAGE,
  'run-not-found': GONE_MESSAGE,
};

function RunStatusBadge({ run }: { run: Run }) {
  return <span className={`run-status run-status-${run.status}`}>{STATUS_LABELS[run.status]}</span>;
}

function RunRow({
  run,
  now,
  selected,
  onSelect,
  buttonRef,
}: {
  run: Run;
  now: number;
  selected: boolean;
  onSelect: () => void;
  buttonRef: (button: HTMLButtonElement | null) => void;
}) {
  const duration = runDuration(run, now);
  return (
    <li>
      <button
        ref={buttonRef}
        type="button"
        className="run-row"
        aria-pressed={selected}
        onClick={onSelect}
      >
        <RunStatusBadge run={run} />
        <span className="run-label">{run.label}</span>
        {run.team && (
          <Badge size="sm" tone="accent">
            {roleLabel(run.team)}
          </Badge>
        )}
        <span className="run-meta muted">
          <span>{formatStart(run)}</span>
          {duration !== null && <span>{duration}</span>}
          {run.exitCode !== null && run.exitCode !== undefined && (
            <span>exit {String(run.exitCode)}</span>
          )}
        </span>
      </button>
    </li>
  );
}

type RunView = 'output' | 'timeline';

const VIEWS: readonly { value: RunView; label: string }[] = [
  { value: 'output', label: 'Output' },
  { value: 'timeline', label: 'Timeline' },
];

// The output as written; it tells the parent when the log has ended.
function OutputLines({ run, onFinished }: { run: Run; onFinished: () => void }) {
  const output = useRunOutput(run.id);
  useEffect(() => {
    if (output.finished) onFinished();
  }, [output.finished, onFinished]);
  return (
    <>
      <RunLines lines={output.lines} count={output.count} label={`Output of ${run.label}`} />
      {output.count === 0 && !output.refused && (
        <p className="muted">{output.finished ? 'The run printed nothing.' : 'No output yet.'}</p>
      )}
      <FormError message={problemMessage(output.refused, MESSAGES, 'Could not load the output.')} />
      {output.retrying && <p className="form-error">Cannot reach the output, retrying.</p>}
    </>
  );
}

function RunOutput({ run, onClose }: { run: Run; onClose: () => void }) {
  const cancel = useCancelRun();
  const headingId = useId();
  const [view, setView] = useState<RunView>('output');
  const [ended, setEnded] = useState(false);
  // the output may report the end before the list does
  const active = isActive(run.status) && !ended;
  const onFinished = useCallback(() => {
    setEnded(true);
  }, []);

  return (
    <div className="run-output" role="region" aria-labelledby={headingId}>
      <div className="run-output-head">
        <h3 id={headingId}>{run.label}</h3>
        <RunStatusBadge run={run} />
        <span className="run-output-actions">
          {active && (
            <Button
              type="button"
              variant="danger"
              disabled={cancel.isPending}
              onClick={() => {
                cancel.mutate(run.id);
              }}
            >
              Cancel run
            </Button>
          )}
          <Button type="button" onClick={onClose}>
            Close
          </Button>
        </span>
      </div>
      {active && (
        <FormError message={problemMessage(cancel.error, MESSAGES, 'Could not cancel the run.')} />
      )}
      <Segmented label="View" value={view} options={VIEWS} onChange={setView} />
      {view === 'output' ? (
        <OutputLines run={run} onFinished={onFinished} />
      ) : (
        <RunTimeline
          runId={run.id}
          active={active}
          inTeam={run.team != null}
          onFinished={onFinished}
        />
      )}
      {run.error && <p className="form-error">{run.error}</p>}
    </div>
  );
}

function RunList({
  runs,
  failedOnly,
  selectedId,
  onSelect,
  buttonRef,
}: {
  runs: Run[];
  failedOnly: boolean;
  selectedId: string | null;
  onSelect: (id: string) => void;
  buttonRef: (id: string) => (button: HTMLButtonElement | null) => void;
}) {
  const now = useNow(runs.some((run) => isActive(run.status)));
  if (runs.length === 0) {
    if (failedOnly) return <p className="muted">No recent failed runs.</p>;
    return (
      <p className="muted">
        No runs yet. Start one with <code>nullradix run start -- PROGRAM</code>.
      </p>
    );
  }
  return (
    <ul className="run-list" aria-label="Runs">
      {runs.map((run) => (
        <RunRow
          key={run.id}
          run={run}
          now={now}
          selected={run.id === selectedId}
          buttonRef={buttonRef(run.id)}
          onSelect={() => {
            onSelect(run.id);
          }}
        />
      ))}
    </ul>
  );
}

export function RunsSection({ allRunsTo }: { allRunsTo: To | undefined }) {
  const failedOnly = allRunsTo !== undefined;
  const { hash, key } = useLocation();
  const heading = useRef<HTMLHeadingElement>(null);
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const rows = useRef(new Map<string, HTMLButtonElement>());
  const { status, data } = useQuery(runsQuery());
  const runs = data ?? [];
  const shown = failedOnly ? runs.filter((run) => run.status === 'failed') : runs;
  const selected = shown.find((run) => run.id === selectedId);

  useEffect(() => {
    if (hash === `#${RUNS_SECTION_ID}`) heading.current?.focus();
  }, [hash, key]);

  const buttonRef = (id: string) => (button: HTMLButtonElement | null) => {
    if (button) rows.current.set(id, button);
    else rows.current.delete(id);
  };

  function close(id: string) {
    setSelectedId(null);
    // hand focus back to the row opening the output
    rows.current.get(id)?.focus();
  }

  return (
    <Panel as="section" className="panel page-section" aria-labelledby={RUNS_SECTION_ID}>
      <div className="dash-card-head">
        <h2 id={RUNS_SECTION_ID} ref={heading} tabIndex={-1}>
          {failedOnly ? 'Failed runs' : 'Runs'}
        </h2>
        {allRunsTo && (
          <Link to={allRunsTo} preventScrollReset>
            Show all runs
          </Link>
        )}
      </div>
      {status === 'pending' && <p className="muted">Loading runs...</p>}
      {status === 'error' && <p className="form-error">Could not load the runs.</p>}
      {status === 'success' && (
        <RunList
          runs={shown}
          failedOnly={failedOnly}
          selectedId={selectedId}
          buttonRef={buttonRef}
          onSelect={(id) => {
            setSelectedId((current) => (current === id ? null : id));
          }}
        />
      )}
      {selected && (
        <RunOutput
          key={selected.id}
          run={selected}
          onClose={() => {
            close(selected.id);
          }}
        />
      )}
    </Panel>
  );
}
