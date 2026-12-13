import { useQuery } from '@tanstack/react-query';
import { useId, useState, type SubmitEvent } from 'react';
import { Alert } from '../../../shared/ui/Alert';
import { Badge } from '../../../shared/ui/Badge';
import { Button } from '../../../shared/ui/Button';
import { Dialog } from '../../../shared/ui/Dialog';
import { EmptyState } from '../../../shared/ui/EmptyState';
import { FormError } from '../../../shared/ui/FormError';
import { Skeleton, SkeletonGroup } from '../../../shared/ui/Skeleton';
import { KIND_LABELS } from '../filter';
import { bodyDiff, fold, hasChange } from '../history/diff';
import { memoryProblem } from '../messages';
import { useBoardName } from '../useScopeLabel';
import {
  archiveCount,
  areaOf,
  canLift,
  defaultKeeper,
  hasFileEntries,
  othersOf,
} from './duplicates';
import {
  duplicatesQuery,
  useDismissDuplicates,
  useLiftDuplicates,
  useMergeDuplicates,
  type DuplicateCluster,
  type DuplicateEntry,
} from './queries';
import '../history/history.css';
import './duplicates.css';

// Unchanged lines kept on each side of a change.
const KEEP = 2;
const SIGNS = { same: ' ', removed: '-', added: '+' } as const;

type Action = 'merge' | 'lift';

function ConfirmDialog({
  action,
  keeper,
  archiving,
  fromFile,
  busy,
  error,
  onConfirm,
  onClose,
}: {
  action: Action;
  keeper: DuplicateEntry;
  archiving: number;
  fromFile: boolean;
  busy: boolean;
  error: string | null;
  onConfirm: () => void;
  onClose: () => void;
}) {
  const titleId = useId();
  const bodyId = useId();
  const lifting = action === 'lift';
  const keepsEntry = !lifting || keeper.scope === 'global';
  function submit(event: SubmitEvent<HTMLFormElement>) {
    event.preventDefault();
    if (!busy) onConfirm();
  }
  return (
    <Dialog
      labelledBy={titleId}
      describedBy={bodyId}
      role="alertdialog"
      className="panel db-dialog"
      onSubmit={submit}
      onEscape={onClose}
    >
      <h2 id={titleId}>{lifting ? 'Lift to General' : 'Merge duplicates'}</h2>
      <div id={bodyId}>
        <p>
          {keepsEntry
            ? `Keep "${keeper.title}" and archive ${String(archiving)} other ${archiving === 1 ? 'entry' : 'entries'}.`
            : `Make "${keeper.title}" an entry of General and archive its ${String(archiving)} ${archiving === 1 ? 'copy' : 'copies'}, the one it came from included.`}{' '}
          Each archived entry is linked to the one that stays, and you can restore it from the
          archive. No text is merged: edit the entry that stays first if it should say more.
        </p>
        {fromFile && (
          <p>
            Entries that follow a file are archived here only. The file is not changed, and the
            entry stays archived when the file syncs again.
          </p>
        )}
      </div>
      <FormError message={error} />
      <div className="actions">
        <Button type="submit" variant="danger" disabled={busy}>
          {lifting ? 'Lift and archive' : 'Merge and archive'}
        </Button>
        <Button type="button" autoFocus onClick={onClose}>
          Cancel
        </Button>
      </div>
    </Dialog>
  );
}

function Compare({ keeper, other }: { keeper: DuplicateEntry; other: DuplicateEntry }) {
  const rows = bodyDiff(`${keeper.title}\n${keeper.text}`, `${other.title}\n${other.text}`);
  return (
    <details className="mem-dup-compare">
      <summary>{`Compare "${other.title}" with the entry that stays`}</summary>
      {hasChange(rows) ? (
        <pre className="mem-diff" tabIndex={0} aria-label={`Changes in ${other.title}`}>
          {fold(rows, KEEP).map((row, index) =>
            row.kind === 'folded' ? (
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
        <p className="mem-dup-note">The text is the same.</p>
      )}
    </details>
  );
}

function Cluster({ cluster, number }: { cluster: DuplicateCluster; number: number }) {
  const boardName = useBoardName();
  const groupId = useId();
  const { entries } = cluster;
  const [keeperId, setKeeperId] = useState(() => defaultKeeper(entries));
  const [confirming, setConfirming] = useState<Action | null>(null);
  const [problem, setProblem] = useState<string | null>(null);
  const merge = useMergeDuplicates();
  const lift = useLiftDuplicates();
  const dismiss = useDismissDuplicates();
  const keeper = entries.find((entry) => entry.id === keeperId) ?? entries[0];
  if (keeper === undefined) return null;
  const others = othersOf(entries, keeper.id);
  const busy = merge.isPending || lift.isPending || dismiss.isPending;

  function run(action: Action) {
    const done = {
      onSuccess: () => {
        setConfirming(null);
      },
    };
    if (keeper === undefined) return;
    if (action === 'merge') merge.mutate({ keeper, others }, done);
    else lift.mutate({ source: keeper, others }, done);
  }
  const confirmError = confirming === null ? null : mutationProblem(confirming);
  function mutationProblem(action: Action): string | null {
    const failed = action === 'merge' ? merge : lift;
    return failed.isError ? memoryProblem(failed.error, 'Could not archive the entries.') : null;
  }
  return (
    <li className="mem-dup" aria-label={`Duplicate group ${String(number)}`}>
      <div className="mem-dup-head">
        <h3>{`${String(entries.length + cluster.more)} entries, ${String(cluster.similarity)}% alike`}</h3>
      </div>
      <fieldset className="mem-dup-keep">
        <legend>Entry that stays</legend>
        {entries.map((entry) => (
          <div key={entry.id} className="mem-dup-entry">
            <label className="mem-dup-pick">
              <input
                type="radio"
                name={groupId}
                checked={entry.id === keeper.id}
                onChange={() => {
                  setKeeperId(entry.id);
                }}
              />
              <span className="mem-dup-title">{entry.title}</span>
              <Badge size="sm">{areaOf(entry, boardName)}</Badge>
              <Badge size="sm">{KIND_LABELS[entry.kind]}</Badge>
              {entry.fromFile && <Badge size="sm">From a file</Badge>}
            </label>
            <pre className="mem-dup-text">{entry.text.slice(0, 400)}</pre>
            {entry.id !== keeper.id && <Compare keeper={keeper} other={entry} />}
          </div>
        ))}
      </fieldset>
      {cluster.more > 0 && (
        <p className="mem-dup-note">{`${String(cluster.more)} more alike entries are not shown; act on these first and they show up again.`}</p>
      )}
      <FormError message={problem} />
      <div className="mem-dup-actions">
        <Button
          type="button"
          disabled={busy || others.length === 0}
          onClick={() => {
            merge.reset();
            setConfirming('merge');
          }}
        >
          Merge into the one that stays
        </Button>
        <Button
          type="button"
          disabled={busy || !canLift(entries)}
          onClick={() => {
            lift.reset();
            setConfirming('lift');
          }}
        >
          Lift to General
        </Button>
        <Button
          type="button"
          variant="ghost"
          disabled={busy}
          onClick={() => {
            setProblem(null);
            dismiss.mutate(entries, {
              onError: (error) => {
                setProblem(memoryProblem(error, 'Could not save that these are not duplicates.'));
              },
            });
          }}
        >
          Not duplicates
        </Button>
      </div>
      {confirming !== null && (
        <ConfirmDialog
          action={confirming}
          keeper={keeper}
          archiving={archiveCount(entries, keeper.id, confirming)}
          fromFile={hasFileEntries(entries)}
          busy={merge.isPending || lift.isPending}
          error={confirmError}
          onConfirm={() => {
            run(confirming);
          }}
          onClose={() => {
            merge.reset();
            lift.reset();
            setConfirming(null);
          }}
        />
      )}
    </li>
  );
}

// Entries that read alike, across projects and General: merge them, or lift one to General.
export function DuplicatesPanel() {
  const duplicates = useQuery(duplicatesQuery());
  if (duplicates.status === 'pending') {
    return (
      <SkeletonGroup label="duplicate entries" className="skeleton-stack">
        <Skeleton variant="block" height="96px" />
        <Skeleton variant="block" height="96px" />
      </SkeletonGroup>
    );
  }
  if (duplicates.status === 'error') {
    return (
      <Alert
        tone="danger"
        title={
          memoryProblem(duplicates.error, 'Could not look for duplicates.') ?? 'Could not load.'
        }
        onRetry={() => {
          void duplicates.refetch();
        }}
      />
    );
  }
  const { clusters, truncated, scanned, threshold } = duplicates.data;
  return (
    <section className="mem-dups" aria-label="Duplicate memory entries">
      <p className="mem-dups-intro">
        {`Active entries whose title and text are at least ${String(threshold)}% alike, found by comparing letter triples, in any project and in General. Merge keeps one and archives the rest; lift to General makes one entry for everyone and archives the project copies. Archived entries stay linked to the one that stays. ${String(scanned)} entries compared.`}
      </p>
      {truncated && (
        <Alert
          tone="warning"
          title="Not every entry was compared: only the newest entries and the most alike groups are shown."
        />
      )}
      {clusters.length === 0 ? (
        <EmptyState
          title="No duplicates found."
          hint="Entries that read alike are listed here when they appear."
        />
      ) : (
        <ul className="mem-dup-clusters" aria-label="Duplicate groups">
          {clusters.map((cluster, index) => (
            <Cluster
              key={cluster.entries.map((entry) => `${entry.id}@${String(entry.version)}`).join(',')}
              cluster={cluster}
              number={index + 1}
            />
          ))}
        </ul>
      )}
    </section>
  );
}
