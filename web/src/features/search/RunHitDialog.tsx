import { useQuery } from '@tanstack/react-query';
import { useId } from 'react';
import { Button } from '../../shared/ui/Button';
import { Dialog } from '../../shared/ui/Dialog';
import { runDetailQuery } from '../runs/dispatchQueries';
import { RunView } from '../runs/RunView';

// A run a hit points at, shown as on the Runs tab of its ticket.
export function RunHitDialog({
  runId,
  title,
  onClose,
}: {
  runId: string;
  title: string;
  onClose: () => void;
}) {
  const titleId = useId();
  const run = useQuery(runDetailQuery(runId));
  return (
    <Dialog
      labelledBy={titleId}
      onEscape={onClose}
      onSubmit={(event) => {
        event.preventDefault();
      }}
      className="panel search-run"
    >
      <div className="search-run-head">
        <h2 id={titleId}>{title}</h2>
        <Button onClick={onClose}>Close</Button>
      </div>
      {run.isPending && <p className="muted">Loading the run...</p>}
      {run.isError && <p className="form-error">Could not load the run.</p>}
      {run.data && <RunView run={run.data} defaultOpen />}
    </Dialog>
  );
}
