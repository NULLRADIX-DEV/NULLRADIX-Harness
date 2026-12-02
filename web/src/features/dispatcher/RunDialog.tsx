import { useQuery } from '@tanstack/react-query';
import { useId } from 'react';
import type { components } from '../../shared/api/client';
import { Button } from '../../shared/ui/Button';
import { Dialog } from '../../shared/ui/Dialog';
import { questionRunsQuery, ticketRunsQuery } from '../runs/dispatchQueries';
import { RunView } from '../runs/RunView';

type RunLine = components['schemas']['DispatcherRunDto'];

// What a running worker does: the run view with its transcript, as on the Runs tab of its ticket.
export function RunDialog({
  run,
  subject,
  onClose,
}: {
  run: RunLine;
  subject: string;
  onClose: () => void;
}) {
  const titleId = useId();
  const aboutQuestion = run.kind === 'research';
  const ticketRuns = useQuery({ ...ticketRunsQuery(subject), enabled: !aboutQuestion });
  const questionRuns = useQuery({ ...questionRunsQuery(subject), enabled: aboutQuestion });
  const runs = aboutQuestion ? questionRuns : ticketRuns;
  const found = runs.data?.find((candidate) => candidate.id === run.id) ?? null;
  return (
    <Dialog
      labelledBy={titleId}
      onEscape={onClose}
      onSubmit={(event) => {
        event.preventDefault();
      }}
      className="panel dispatcher-dialog dispatcher-run"
    >
      <div className="dispatcher-dialog-head">
        <h2 id={titleId}>{`Run of ${subject}`}</h2>
        <Button onClick={onClose}>Close</Button>
      </div>
      {runs.isPending && <p className="muted">Loading the run...</p>}
      {runs.isError && <p className="form-error">Could not load the run.</p>}
      {runs.isSuccess && found === null && <p className="muted">The run is gone.</p>}
      {found !== null && <RunView run={found} defaultOpen />}
    </Dialog>
  );
}
