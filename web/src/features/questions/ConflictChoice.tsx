import { Button } from '../../shared/ui/Button';

// A save met a newer version: the person reloads it or keeps their change on top of it.
export function ConflictChoice({
  questionKey,
  pending,
  busy,
  onReload,
  onKeep,
}: {
  questionKey: string;
  pending: string;
  busy: boolean;
  onReload: () => void;
  onKeep: () => void;
}) {
  return (
    <div role="alertdialog" aria-label="Save conflict" className="qx-conflict">
      <p>
        {questionKey} changed in the meantime, for example by a new research. {pending} is not saved
        yet.
      </p>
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
        <Button type="button" className="small" disabled={busy} onClick={onKeep}>
          Keep mine
        </Button>
      </div>
    </div>
  );
}
