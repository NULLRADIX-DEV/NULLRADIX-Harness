import { useId, type SubmitEvent } from 'react';
import { Button } from '../../shared/ui/Button';
import { Dialog } from '../../shared/ui/Dialog';
import { tickets } from './bulkRules';

const LISTED = 10;

// There is no way back from a delete, so it is asked once for all of them.
export function BulkDeleteDialog({
  keys,
  onConfirm,
  onClose,
}: {
  keys: readonly string[];
  onConfirm: () => void;
  onClose: () => void;
}) {
  const titleId = useId();
  const bodyId = useId();
  function submit(event: SubmitEvent<HTMLFormElement>) {
    event.preventDefault();
    onConfirm();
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
      <h2 id={titleId}>Delete {tickets(keys.length)}</h2>
      <div id={bodyId}>
        <p>Delete {tickets(keys.length)} for good? This cannot be undone.</p>
        <p className="muted">
          {keys.slice(0, LISTED).join(', ')}
          {keys.length > LISTED ? ` +${String(keys.length - LISTED)} more` : ''}
        </p>
      </div>
      <div className="actions">
        <Button type="submit" variant="danger">
          Delete tickets
        </Button>
        <Button type="button" autoFocus onClick={onClose}>
          Cancel
        </Button>
      </div>
    </Dialog>
  );
}
