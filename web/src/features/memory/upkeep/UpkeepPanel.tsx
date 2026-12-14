import { useQuery } from '@tanstack/react-query';
import { useId, useState } from 'react';
import { Link } from 'react-router';
import { Alert } from '../../../shared/ui/Alert';
import { Badge } from '../../../shared/ui/Badge';
import { Button } from '../../../shared/ui/Button';
import { EmptyState } from '../../../shared/ui/EmptyState';
import { FormError } from '../../../shared/ui/FormError';
import { Skeleton, SkeletonGroup } from '../../../shared/ui/Skeleton';
import { Switch } from '../../../shared/ui/Switch';
import { KIND_LABELS } from '../filter';
import { memoryProblem } from '../messages';
import { memoryQuery } from '../queries';
import {
  consolidationQuery,
  useReviewMemory,
  useRunConsolidation,
  useSwitchConsolidation,
  type ConsolidationReport,
  type UpkeepEntry,
} from './queries';
import { REVIEW_DAYS, entryLink, plural, reviewIn } from './upkeep';
import './upkeep.css';

const TIME = new Intl.DateTimeFormat(undefined, { dateStyle: 'medium', timeStyle: 'short' });
const DAY = new Intl.DateTimeFormat(undefined, { dateStyle: 'medium' });

function area(entry: UpkeepEntry): string {
  return entry.projectKey ?? 'General';
}

function Counts({
  report,
  onDuplicates,
}: {
  report: ConsolidationReport;
  onDuplicates: () => void;
}) {
  return (
    <dl className="mem-upkeep-counts" aria-label="Last findings">
      <div className="mem-upkeep-count">
        <dt>Stale entries</dt>
        <dd>{report.stale.toLocaleString()}</dd>
      </div>
      <div className="mem-upkeep-count">
        <dt>Unused for 90 days</dt>
        <dd>{report.unused.toLocaleString()}</dd>
      </div>
      <div className="mem-upkeep-count">
        <dt>Duplicate groups</dt>
        <dd>
          {report.duplicateGroups == null
            ? 'Not scanned'
            : `${report.duplicateGroups.toLocaleString()}${report.duplicatesTruncated ? '+' : ''}`}{' '}
          {report.duplicateGroups != null && report.duplicateGroups > 0 && (
            <Button type="button" variant="ghost" onClick={onDuplicates}>
              Review duplicates
            </Button>
          )}
        </dd>
      </div>
      <div className="mem-upkeep-count">
        <dt>Descriptions filled</dt>
        <dd>{report.descriptionsFilled.toLocaleString()}</dd>
      </div>
    </dl>
  );
}

// A stale entry: open it, mark it reviewed, or review it again in 90 days.
function StaleRow({ entry }: { entry: UpkeepEntry }) {
  const detail = useQuery(memoryQuery(entry.id));
  const review = useReviewMemory();
  const [problem, setProblem] = useState<string | null>(null);
  const version = detail.data?.version;

  function mark(reviewAt?: number) {
    if (version === undefined) return;
    setProblem(null);
    review.mutate(
      reviewAt === undefined ? { id: entry.id, version } : { id: entry.id, version, reviewAt },
      {
        onError: (error) => {
          setProblem(memoryProblem(error, 'Could not update the review date.'));
        },
      },
    );
  }

  return (
    <li className="mem-upkeep-row">
      <Link className="mem-upkeep-title" to={entryLink(entry.id, entry.projectKey)}>
        {entry.title}
      </Link>
      <span className="mem-upkeep-facts">
        <Badge>{KIND_LABELS[entry.kind]}</Badge>
        <span>{area(entry)}</span>
        <span>
          due <time dateTime={new Date(entry.at).toISOString()}>{DAY.format(entry.at)}</time>
        </span>
        {entry.codeChanged && <Badge tone="waiting">Code changed</Badge>}
        {entry.codeGone && <Badge tone="danger">Code gone</Badge>}
      </span>
      <span className="mem-upkeep-actions">
        <Button
          type="button"
          disabled={version === undefined || review.isPending}
          aria-label={`Mark ${entry.title} as reviewed`}
          onClick={() => {
            mark();
          }}
        >
          Reviewed
        </Button>
        <Button
          type="button"
          variant="ghost"
          disabled={version === undefined || review.isPending}
          aria-label={`Review ${entry.title} again in ${String(REVIEW_DAYS)} days`}
          onClick={() => {
            mark(reviewIn(REVIEW_DAYS, Date.now()));
          }}
        >
          In {REVIEW_DAYS} days
        </Button>
      </span>
      <FormError message={problem} />
    </li>
  );
}

function UnusedRow({ entry }: { entry: UpkeepEntry }) {
  return (
    <li className="mem-upkeep-row">
      <Link className="mem-upkeep-title" to={entryLink(entry.id, entry.projectKey)}>
        {entry.title}
      </Link>
      <span className="mem-upkeep-facts">
        <Badge>{KIND_LABELS[entry.kind]}</Badge>
        <span>{area(entry)}</span>
        <span>
          since <time dateTime={new Date(entry.at).toISOString()}>{DAY.format(entry.at)}</time>
        </span>
      </span>
    </li>
  );
}

// The daily pass over memory: what it found, what waits for a look, and its switch.
export function UpkeepPanel({ onDuplicates }: { onDuplicates: () => void }) {
  const status = useQuery(consolidationQuery());
  const toggle = useSwitchConsolidation();
  const run = useRunConsolidation();
  const switchId = useId();
  const [now] = useState(() => Date.now());
  const [problem, setProblem] = useState<string | null>(null);

  if (status.status === 'pending') {
    return (
      <SkeletonGroup label="consolidation" className="skeleton-stack">
        <Skeleton variant="block" height="36px" />
        <Skeleton variant="block" height="96px" />
      </SkeletonGroup>
    );
  }
  if (status.status === 'error') {
    return (
      <Alert
        tone="danger"
        title={
          memoryProblem(status.error, 'Could not load the consolidation.') ?? 'Could not load.'
        }
        onRetry={() => {
          void status.refetch();
        }}
      />
    );
  }
  const { enabled, lastRun, stale, unused, trackingSince } = status.data;
  // use was counted for less than 90 days: an empty list would only mislead
  const counting = trackingSince != null && now < reviewIn(REVIEW_DAYS, trackingSince);
  return (
    <section className="mem-upkeep" aria-label="Memory consolidation">
      <div className="mem-upkeep-head">
        <p className="mem-upkeep-intro">
          Once a day, from 3:00 local time on, the daemon fills missing descriptions from the entry
          text, flags entries whose review date has passed, lists entries nobody used for 90 days
          and counts duplicate groups. It never merges, archives or rewrites a description a person
          wrote. Stale entries leave the compact index until you review them.
        </p>
        <span className="mem-upkeep-switch">
          <Switch
            id={switchId}
            checked={enabled}
            disabled={toggle.isPending}
            onChange={(checked) => {
              setProblem(null);
              toggle.mutate(checked, {
                onError: (error) => {
                  setProblem(memoryProblem(error, 'Could not switch the daily pass.'));
                },
              });
            }}
          />
          <label htmlFor={switchId}>Run daily</label>
        </span>
        <Button
          type="button"
          variant="primary"
          disabled={run.isPending}
          onClick={() => {
            setProblem(null);
            run.mutate(undefined, {
              onError: (error) => {
                setProblem(memoryProblem(error, 'Could not run the consolidation.'));
              },
            });
          }}
        >
          {run.isPending ? 'Running...' : 'Run now'}
        </Button>
      </div>
      <FormError message={problem} />
      {lastRun == null ? (
        <p className="mem-upkeep-last">Not run yet.</p>
      ) : (
        <>
          <p className="mem-upkeep-last">
            Last run{' '}
            <time dateTime={new Date(lastRun.ranAt).toISOString()}>
              {TIME.format(lastRun.ranAt)}
            </time>
            {lastRun.manual ? ', started by you.' : ', on schedule.'}
          </p>
          <Counts report={lastRun} onDuplicates={onDuplicates} />
        </>
      )}
      <div className="mem-upkeep-list">
        <h2>Stale entries ({stale.total.toLocaleString()})</h2>
        {stale.items.length === 0 ? (
          <EmptyState
            title="No stale entry."
            hint="Entries whose review date has passed are listed here."
          />
        ) : (
          <ul className="mem-upkeep-rows" aria-label="Stale entries">
            {stale.items.map((entry) => (
              <StaleRow key={entry.id} entry={entry} />
            ))}
          </ul>
        )}
        {stale.total > stale.items.length && (
          <p className="mem-upkeep-last">
            {plural(stale.total - stale.items.length, 'more entry', 'more entries')} not shown.
          </p>
        )}
      </div>
      <div className="mem-upkeep-list">
        <h2>Unused for 90 days ({unused.total.toLocaleString()})</h2>
        {counting ? (
          <p className="mem-upkeep-last">
            Use is tracked since {DAY.format(trackingSince)}. Entries are listed here once use has
            been counted for 90 days.
          </p>
        ) : unused.items.length === 0 ? (
          <EmptyState
            title="No unused entry."
            hint="Entries older than 90 days that no agent read or found are candidates for archiving."
          />
        ) : (
          <ul className="mem-upkeep-rows" aria-label="Unused entries">
            {unused.items.map((entry) => (
              <UnusedRow key={entry.id} entry={entry} />
            ))}
          </ul>
        )}
        {unused.total > unused.items.length && (
          <p className="mem-upkeep-last">
            {plural(unused.total - unused.items.length, 'more entry', 'more entries')} not shown.
          </p>
        )}
      </div>
    </section>
  );
}
