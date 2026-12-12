import { useQuery } from '@tanstack/react-query';
import { useId } from 'react';
import { Alert } from '../../../shared/ui/Alert';
import { Button } from '../../../shared/ui/Button';
import { Skeleton, SkeletonGroup } from '../../../shared/ui/Skeleton';
import { memoryProblem } from '../messages';
import { bodyDiff, fieldChanges, fold, hasChange, type ScopeNames } from './diff';
import { actorLabel, changeLabel } from './labels';
import { versionQuery, type VersionSummary } from './queries';

// Unchanged lines kept on each side of a change.
const KEEP = 3;
const SIGNS = { same: ' ', removed: '-', added: '+' } as const;

const TIME = new Intl.DateTimeFormat(undefined, { dateStyle: 'medium', timeStyle: 'short' });

// What one change did: the fields that differ, the line diff of the body, and the restore.
export function VersionView({
  id,
  summary,
  names,
  canRestore,
  onRestore,
}: {
  id: string;
  summary: VersionSummary;
  names: ScopeNames;
  canRestore: boolean;
  onRestore: () => void;
}) {
  const headingId = useId();
  const detail = useQuery(versionQuery(id, summary.version));
  const heading = `Version ${String(summary.version)}`;
  if (detail.status === 'pending') {
    return (
      <SkeletonGroup label="version" className="skeleton-stack">
        <Skeleton variant="block" height="96px" />
      </SkeletonGroup>
    );
  }
  if (detail.status === 'error') {
    return (
      <Alert
        tone="danger"
        title={memoryProblem(detail.error, 'Could not load the version.') ?? 'Could not load.'}
        onRetry={() => {
          void detail.refetch();
        }}
      />
    );
  }
  const { before } = detail.data;
  const after = detail.data.after ?? null;
  const fields = after === null ? [] : fieldChanges(before, after, names);
  const rows = after === null ? [] : bodyDiff(before.body, after.body);
  return (
    <section className="mem-version-view" aria-labelledby={headingId}>
      <h3 id={headingId}>{heading}</h3>
      <p className="muted">
        {changeLabel(summary.change)} by {actorLabel(summary.by)} on {TIME.format(summary.at)}. The
        entry as it was before, against the entry the change made.
      </p>
      {after === null && (
        <p className="muted">
          {before.kind === 'journal'
            ? 'Lines were added since this version.'
            : 'The state after this change is not kept any more.'}
        </p>
      )}
      {fields.length > 0 && (
        <table className="mem-field-changes">
          <caption>Field changes</caption>
          <thead>
            <tr>
              <th scope="col">Field</th>
              <th scope="col">Before</th>
              <th scope="col">After</th>
            </tr>
          </thead>
          <tbody>
            {fields.map((change) => (
              <tr key={change.field}>
                <th scope="row">{change.label}</th>
                <td>{change.before}</td>
                <td>{change.after}</td>
              </tr>
            ))}
          </tbody>
        </table>
      )}
      {after === null ? null : hasChange(rows) ? (
        <pre className="mem-diff" role="region" aria-label="Body changes" tabIndex={0}>
          {fold(rows, KEEP).map((row, index) =>
            row.kind === 'folded' ? (
              // the lines repeat; their place in the diff is their identity
              <span key={`${String(index)}:folded`} className="mem-diff-line is-folded">
                {`  ... ${String(row.count)} unchanged lines\n`}
              </span>
            ) : (
              <span key={`${String(index)}:${row.text}`} className={`mem-diff-line is-${row.kind}`}>
                {`${SIGNS[row.kind]} ${row.text}\n`}
              </span>
            ),
          )}
        </pre>
      ) : (
        <p className="muted">The text did not change.</p>
      )}
      {canRestore && (
        <div className="actions">
          <Button type="button" onClick={onRestore}>
            Restore this version
          </Button>
        </div>
      )}
    </section>
  );
}
