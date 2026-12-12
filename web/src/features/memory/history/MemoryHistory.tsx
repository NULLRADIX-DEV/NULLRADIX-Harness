import { useInfiniteQuery } from '@tanstack/react-query';
import { useId, useState, type SubmitEvent } from 'react';
import { Alert } from '../../../shared/ui/Alert';
import { Badge } from '../../../shared/ui/Badge';
import { Button } from '../../../shared/ui/Button';
import { Dialog } from '../../../shared/ui/Dialog';
import { FormError } from '../../../shared/ui/FormError';
import { Skeleton, SkeletonGroup } from '../../../shared/ui/Skeleton';
import { useToast } from '../../../shared/ui/Toast';
import { memoryProblem } from '../messages';
import type { Memory } from '../queries';
import { useScopeNames } from './useScopeNames';
import { VersionView } from './VersionView';
import { actorLabel, changeLabel } from './labels';
import { useRestoreVersion, versionsQuery, type VersionSummary } from './queries';
import './history.css';

const TIME = new Intl.DateTimeFormat(undefined, { dateStyle: 'medium', timeStyle: 'short' });

function RestoreDialog({
  version,
  busy,
  error,
  onRestore,
  onClose,
}: {
  version: VersionSummary;
  busy: boolean;
  error: string | null;
  onRestore: () => void;
  onClose: () => void;
}) {
  const titleId = useId();
  const bodyId = useId();
  function submit(event: SubmitEvent<HTMLFormElement>) {
    event.preventDefault();
    if (!busy) onRestore();
  }
  return (
    <Dialog
      labelledBy={titleId}
      describedBy={bodyId}
      className="panel db-dialog"
      onSubmit={submit}
      onEscape={onClose}
    >
      <h2 id={titleId}>Restore version {version.version}</h2>
      <p id={bodyId}>
        The entry gets the content it had on {TIME.format(version.at)}, before the change. Its state
        stays as it is. The restore is saved as a new version, so nothing is lost.
      </p>
      <FormError message={error} />
      <div className="actions">
        <Button type="submit" variant="primary" disabled={busy}>
          Restore version
        </Button>
        <Button type="button" autoFocus onClick={onClose}>
          Cancel
        </Button>
      </div>
    </Dialog>
  );
}

// The old states of an entry, newest change first, each with its diff and a restore.
export function MemoryHistory({ memory }: { memory: Memory }) {
  const toast = useToast();
  const names = useScopeNames();
  const versions = useInfiniteQuery(versionsQuery(memory.id));
  const [picked, setPicked] = useState<number | null>(null);
  const [restoring, setRestoring] = useState<VersionSummary | null>(null);
  const restore = useRestoreVersion();
  // the list reads the newest pages first; a version that was dropped stops being offered
  const items = versions.data?.pages.flatMap((page) => page.items) ?? [];
  const selected = items.find((item) => item.version === picked) ?? null;

  if (versions.data === undefined) {
    if (versions.status === 'pending') {
      return (
        <SkeletonGroup label="history" className="skeleton-stack">
          <Skeleton variant="block" height="32px" />
          <Skeleton variant="block" height="32px" />
        </SkeletonGroup>
      );
    }
    return (
      <Alert
        tone="danger"
        title={memoryProblem(versions.error, 'Could not load the history.') ?? 'Could not load.'}
        onRetry={() => {
          void versions.refetch();
        }}
      />
    );
  }
  if (items.length === 0) {
    return (
      <p className="muted mem-history-empty">
        No earlier versions yet. The history starts with the first change.
      </p>
    );
  }
  return (
    <div className="mem-history">
      <ul className="mem-versions" aria-label="Versions">
        {items.map((item) => (
          <li key={item.version}>
            <button
              type="button"
              className="mem-version"
              aria-pressed={item.version === picked}
              aria-label={`Version ${String(item.version)}: ${changeLabel(item.change)} by ${actorLabel(item.by)}, ${TIME.format(item.at)}`}
              onClick={() => {
                setPicked(item.version === picked ? null : item.version);
              }}
            >
              <span className="mem-version-head">
                <Badge>{changeLabel(item.change)}</Badge>
                <span className="mem-version-by">{actorLabel(item.by)}</span>
                <time className="muted" dateTime={new Date(item.at).toISOString()}>
                  {TIME.format(item.at)}
                </time>
              </span>
              <span className="mem-version-title">{item.title}</span>
            </button>
          </li>
        ))}
      </ul>
      {versions.hasNextPage && (
        <Button
          type="button"
          disabled={versions.isFetchingNextPage}
          onClick={() => {
            void versions.fetchNextPage();
          }}
        >
          Load older versions
        </Button>
      )}
      {versions.isFetchNextPageError && (
        <FormError message={memoryProblem(versions.error, 'Could not load older versions.')} />
      )}
      {selected !== null && (
        <VersionView
          id={memory.id}
          summary={selected}
          names={names}
          canRestore={memory.state !== 'rejected'}
          onRestore={() => {
            restore.reset();
            setRestoring(selected);
          }}
        />
      )}
      {restoring !== null && (
        <RestoreDialog
          version={restoring}
          busy={restore.isPending}
          error={restore.error === null ? null : memoryProblem(restore.error, 'Could not restore.')}
          onClose={() => {
            setRestoring(null);
          }}
          onRestore={() => {
            restore.mutate(
              { id: memory.id, version: restoring.version, current: memory.version },
              {
                onSuccess: () => {
                  setRestoring(null);
                  toast({ message: `Version ${String(restoring.version)} restored` });
                },
              },
            );
          }}
        />
      )}
    </div>
  );
}
