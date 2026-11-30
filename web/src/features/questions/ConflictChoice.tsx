import { Button } from '../../shared/ui/Button';

// A save met a newer version: reload it, or keep the change once the newer version is here.
export function ConflictChoice({
  questionKey,
  pending,
  busy,
  loaded,
  onReload,
  onKeep,
}: {
  questionKey: string;
  pending: string;
  busy: boolean;
  loaded: boolean;
  onReload: () => void;
  onKeep: () => void;
}) {
  return (
    <div role="alertdialog" aria-label="Save conflict" className="qx-conflict">
      <p>
        {questionKey} changed in the meantime, for example by a new research. {pending} is not saved
        yet.
      </p>
      {!loaded && (
        <p className="muted" role="status">
          Waiting for the newer version...
        </p>
      )}
      <div className="qx-actions">
        <Button
          type="button"
          variant="primary"
          className="small"
          disabled={busy}
          onClick={onReload}
        >
          Reload
        </Button>
        <Button type="button" className="small" disabled={busy || !loaded} onClick={onKeep}>
          Keep mine
        </Button>
      </div>
    </div>
  );
}
