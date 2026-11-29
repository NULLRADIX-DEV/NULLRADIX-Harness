import { useEffect, useState } from 'react';
import { canOpenWorktree, openWorktree, type WorktreeTarget } from '../../shared/lib/desktop';
import { Button } from '../../shared/ui/Button';
import { FormError } from '../../shared/ui/FormError';
import type { Ticket } from '../tickets/queries';

const PLACES: readonly { target: WorktreeTarget; label: string; text: string }[] = [
  { target: 'code', label: 'Open the worktree in VS Code', text: 'VS Code' },
  { target: 'terminal', label: 'Open a terminal in the worktree', text: 'Terminal' },
  { target: 'folder', label: 'Show the worktree in the file manager', text: 'Files' },
];

// How long the button says it copied.
export const COPIED_MS = 2000;

type CopyState = 'idle' | 'copied' | 'failed' | 'unavailable';

function CopyButton({ text, label, what }: { text: string; label: string; what: string }) {
  const [state, setState] = useState<CopyState>('idle');

  useEffect(() => {
    if (state !== 'copied') return undefined;
    const timer = setTimeout(() => {
      setState('idle');
    }, COPIED_MS);
    return () => {
      clearTimeout(timer);
    };
  }, [state]);

  function copy() {
    // only secure pages have a clipboard; a plain http address elsewhere has none
    if (!('clipboard' in navigator)) {
      setState('unavailable');
      return;
    }
    navigator.clipboard.writeText(text).then(
      () => {
        setState('copied');
      },
      () => {
        setState('failed');
      },
    );
  }

  return (
    <>
      <Button type="button" className="small" aria-label={label} onClick={copy}>
        {state === 'copied' ? 'Copied' : `Copy ${what}`}
      </Button>
      {state === 'failed' && <FormError message={`The ${what} could not be copied.`} />}
      {state === 'unavailable' && (
        <FormError
          message={`This page cannot use the clipboard; select the ${what} above and copy it.`}
        />
      )}
    </>
  );
}

function WorktreePlaces({ ticket, worktree }: { ticket: Ticket; worktree: string }) {
  const [failure, setFailure] = useState<string | null>(null);
  if (!canOpenWorktree()) {
    return (
      <>
        <p className="muted">Open the worktree from the desktop app, or copy its folder.</p>
        <div className="db-work-actions">
          <CopyButton text={worktree} label="Copy the worktree folder" what="folder" />
        </div>
      </>
    );
  }
  return (
    <>
      <div className="db-work-actions">
        {PLACES.map((place) => (
          <Button
            key={place.target}
            type="button"
            className="small"
            aria-label={place.label}
            onClick={() => {
              setFailure(null);
              openWorktree(ticket.key, place.target).catch((error: unknown) => {
                setFailure(error instanceof Error ? error.message : String(error));
              });
            }}
          >
            {place.text}
          </Button>
        ))}
      </div>
      <FormError message={failure} />
    </>
  );
}

// Where the work on a ticket happens, with ways to open it and its diff.
export function TicketWork({
  ticket,
  onShowDiff,
}: {
  ticket: Ticket;
  onShowDiff?: (() => void) | undefined;
}) {
  const rows: [string, string | null | undefined][] = [
    ['Target branch', ticket.targetBranch],
    ['Branch', ticket.branch],
    ['Worktree', ticket.worktree],
  ];
  const shown = rows.filter((row): row is [string, string] => Boolean(row[1]));
  if (shown.length === 0) return null;
  const { branch, worktree } = ticket;
  return (
    <section className="db-side-section" aria-label="Work">
      <h3 className="db-side-title">Work</h3>
      <dl className="db-work-list">
        {shown.map(([label, value]) => (
          <div key={label}>
            <dt>{label}</dt>
            <dd className="mono">{value}</dd>
          </div>
        ))}
      </dl>
      {branch && (
        <div className="db-work-actions">
          <CopyButton text={branch} label="Copy the branch name" what="branch" />
          {onShowDiff && (
            <Button type="button" className="small" onClick={onShowDiff}>
              Show diff
            </Button>
          )}
        </div>
      )}
      {worktree && <WorktreePlaces ticket={ticket} worktree={worktree} />}
    </section>
  );
}
