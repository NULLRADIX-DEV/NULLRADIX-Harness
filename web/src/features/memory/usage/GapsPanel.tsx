import { useQuery } from '@tanstack/react-query';
import { useId, useMemo, useState, type SubmitEvent } from 'react';
import { Alert } from '../../../shared/ui/Alert';
import { Button } from '../../../shared/ui/Button';
import { Dialog } from '../../../shared/ui/Dialog';
import { EmptyState } from '../../../shared/ui/EmptyState';
import { FormError } from '../../../shared/ui/FormError';
import { Skeleton, SkeletonGroup } from '../../../shared/ui/Skeleton';
import { boardsQuery } from '../../boards/queries';
import type { Project } from '../../projects/queries';
import { useScopeNames } from '../history/useScopeNames';
import { memoryProblem } from '../messages';
import { memoryGapsQuery, useClearGaps, useDismissGap, type MemoryGap } from './queries';
import { gapInProject, gapScopeLabel } from './usage';
import './usage.css';

const TIME = new Intl.DateTimeFormat(undefined, { dateStyle: 'medium', timeStyle: 'short' });

function ClearDialog({
  busy,
  error,
  onClear,
  onClose,
}: {
  busy: boolean;
  error: string | null;
  onClear: () => void;
  onClose: () => void;
}) {
  const titleId = useId();
  const bodyId = useId();
  function submit(event: SubmitEvent<HTMLFormElement>) {
    event.preventDefault();
    if (!busy) onClear();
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
      <h2 id={titleId}>Clear all searches</h2>
      <p id={bodyId}>
        Drop every search without a hit from the list? Agents add new ones as they go.
      </p>
      <FormError message={error} />
      <div className="actions">
        <Button type="submit" variant="danger" disabled={busy}>
          Clear all
        </Button>
        <Button type="button" autoFocus onClick={onClose}>
          Cancel
        </Button>
      </div>
    </Dialog>
  );
}

// The searches agents made that found no entry: what the memory lacks; of a project, its own.
export function GapsPanel({ project }: { project?: Project | undefined }) {
  const gaps = useQuery(memoryGapsQuery());
  const boards = useQuery(boardsQuery());
  const projectId = project?.id;
  const shown = useMemo(() => {
    if (projectId === undefined) return gaps.data ?? [];
    const own = new Set(
      (boards.data ?? []).filter((board) => board.projectId === projectId).map((board) => board.id),
    );
    return (gaps.data ?? []).filter((gap) => gapInProject(gap.scope, projectId, own));
  }, [gaps.data, boards.data, projectId]);
  const names = useScopeNames();
  const dismiss = useDismissGap();
  const clear = useClearGaps();
  const [clearing, setClearing] = useState(false);
  const [problem, setProblem] = useState<string | null>(null);

  function dismissGap(gap: MemoryGap) {
    setProblem(null);
    dismiss.mutate(
      { query: gap.query, scope: gap.scope },
      {
        onError: (error) => {
          setProblem(memoryProblem(error, 'Could not dismiss the search.'));
        },
      },
    );
  }

  if (gaps.status === 'pending') {
    return (
      <SkeletonGroup label="searches without a hit" className="skeleton-stack">
        <Skeleton variant="block" height="36px" />
        <Skeleton variant="block" height="36px" />
      </SkeletonGroup>
    );
  }
  if (gaps.status === 'error') {
    return (
      <Alert
        tone="danger"
        title={memoryProblem(gaps.error, 'Could not load the searches.') ?? 'Could not load.'}
        onRetry={() => {
          void gaps.refetch();
        }}
      />
    );
  }
  return (
    <section className="mem-gaps" aria-label="Memory search gaps">
      <div className="mem-gaps-head">
        <p className="mem-gaps-intro">
          Searches by agents that found no entry, newest first. Write down what they looked for,
          then dismiss the search. Kept for 90 days, at most 500. Counts are approximate and refresh
          when you reload or return to this tab.
        </p>
        {project === undefined && (
          <Button
            type="button"
            disabled={shown.length === 0}
            onClick={() => {
              setClearing(true);
            }}
          >
            Clear all
          </Button>
        )}
      </div>
      <FormError message={problem} />
      {shown.length === 0 ? (
        <EmptyState
          title="No search without a hit."
          hint="Searches of agents that find nothing are listed here."
        />
      ) : (
        <ul className="mem-gap-rows" aria-label="Searches without a hit">
          {shown.map((gap) => (
            <li key={`${gap.scope}\n${gap.query}`} className="mem-gap">
              <span className="mem-gap-query mono">{gap.query}</span>
              <span className="mem-gap-facts">
                <span className="mem-gap-scope">{gapScopeLabel(gap.scope, names)}</span>
                <span className="mem-gap-count">
                  {gap.count} {gap.count === 1 ? 'time' : 'times'}
                </span>
                <time className="mem-gap-time" dateTime={new Date(gap.lastSeenAt).toISOString()}>
                  {TIME.format(gap.lastSeenAt)}
                </time>
              </span>
              <Button
                type="button"
                variant="ghost"
                aria-label={`Dismiss the search ${gap.query} in ${gapScopeLabel(gap.scope, names)}`}
                disabled={dismiss.isPending}
                onClick={() => {
                  dismissGap(gap);
                }}
              >
                Dismiss
              </Button>
            </li>
          ))}
        </ul>
      )}
      {clearing && (
        <ClearDialog
          busy={clear.isPending}
          error={clear.isError ? memoryProblem(clear.error, 'Could not clear the searches.') : null}
          onClear={() => {
            clear.mutate(undefined, {
              onSuccess: () => {
                setClearing(false);
              },
            });
          }}
          onClose={() => {
            clear.reset();
            setClearing(false);
          }}
        />
      )}
    </section>
  );
}
