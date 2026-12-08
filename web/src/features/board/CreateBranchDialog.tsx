import { useId, useState, type SubmitEvent } from 'react';
import { Button } from '../../shared/ui/Button';
import { Dialog } from '../../shared/ui/Dialog';
import { FormError } from '../../shared/ui/FormError';
import { useCreateBranch, type CreatedBranch } from '../knownValues/queries';
import { createBranchProblem } from './boardMessages';

// Asks before a branch is made in the board's repository; the server decides about the checkout.
export function CreateBranchDialog({
  projectId,
  boardId,
  name,
  onClose,
  onCreated,
}: {
  projectId: string;
  boardId: string;
  name: string;
  onClose: () => void;
  onCreated: (created: CreatedBranch) => void;
}) {
  const create = useCreateBranch();
  const [error, setError] = useState<string | null>(null);
  const titleId = useId();
  const hintId = useId();
  const busy = create.isPending;

  function cancel() {
    if (!busy) onClose();
  }

  function submit(event: SubmitEvent<HTMLFormElement>) {
    event.preventDefault();
    if (busy) return;
    setError(null);
    create.mutate(
      { projectId, boardId, name },
      {
        onSuccess: onCreated,
        onError: (failure) => {
          setError(createBranchProblem(failure));
        },
      },
    );
  }

  return (
    <Dialog
      labelledBy={titleId}
      describedBy={hintId}
      role="alertdialog"
      className="panel db-dialog"
      onSubmit={submit}
      onEscape={cancel}
      backdropPending={busy}
    >
      <h2 id={titleId}>Create branch {name}?</h2>
      <p id={hintId} className="muted">
        NULLRADIX creates it locally in the board&apos;s repository, from origin/{name} if that
        exists, else from the checked-out branch. Nothing is pushed.
      </p>
      <FormError message={error} />
      <div className="actions">
        <Button type="submit" variant="primary" autoFocus disabled={busy}>
          Create
        </Button>
        <Button type="button" disabled={busy} onClick={cancel}>
          Cancel
        </Button>
      </div>
    </Dialog>
  );
}
