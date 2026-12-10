import type { ReactNode } from 'react';
import { Button } from './Button';
import './conflictChoice.css';

// A save met a newer version: load it, or keep the change once the newer version is here.
export function ConflictChoice({
  label,
  message,
  reloadLabel,
  busy,
  loaded,
  autoFocus = false,
  onReload,
  onKeep,
  extra,
}: {
  label: string;
  message: ReactNode;
  reloadLabel: string;
  busy: boolean;
  loaded: boolean;
  // Puts the focus on the reload button when the choice opens.
  autoFocus?: boolean;
  onReload: () => void;
  // Left out where there is nothing of the person's own to keep.
  onKeep?: () => void;
  // Another action next to the reload, such as copying the person's own text.
  extra?: ReactNode;
}) {
  return (
    <div
      role="alertdialog"
      aria-label={label}
      className="conflict-choice"
      onKeyDown={(event) => {
        // an Escape in the choice must not close what holds it
        if (event.key === 'Escape') event.stopPropagation();
      }}
    >
      <p>{message}</p>
      {!loaded && (
        <p className="muted" role="status">
          Waiting for the newer version...
        </p>
      )}
      <div className="conflict-choice-actions">
        <Button
          type="button"
          variant="primary"
          className="small"
          autoFocus={autoFocus}
          disabled={busy}
          onClick={onReload}
        >
          {reloadLabel}
        </Button>
        {extra}
        {onKeep && (
          <Button type="button" className="small" disabled={busy || !loaded} onClick={onKeep}>
            Keep mine
          </Button>
        )}
      </div>
    </div>
  );
}
