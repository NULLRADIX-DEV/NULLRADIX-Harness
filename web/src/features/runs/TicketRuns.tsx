import { useQuery } from '@tanstack/react-query';
import { TicketCost } from '../costs/TicketCost';
import { ticketRunsQuery } from './dispatchQueries';
import { useEstimate } from '../estimates/queries';
import { isActive } from './queries';
import { RunView } from './RunView';

// Runs of one ticket, newest first; the newest and active ones start open.
export function TicketRuns({ ticketKey }: { ticketKey: string }) {
  const { status, data } = useQuery(ticketRunsQuery(ticketKey));
  const estimate = useEstimate(ticketKey).data;
  const budget = estimate?.state === 'confirmed' ? (estimate.budgetMinutes ?? null) : null;
  // a run from before the confirmation was not held to this budget
  const since = estimate?.confirmedAt ?? 0;
  if (status === 'pending') return <p className="muted">Loading runs...</p>;
  if (status === 'error') return <p className="form-error">Could not load the runs.</p>;
  if (data.length === 0) return <p className="muted">No runs for this ticket yet.</p>;
  return (
    <>
      <TicketCost ticketKey={ticketKey} />
      <div className="run-cards">
        {data.map((run, index) => (
          <RunView
            key={run.id}
            run={run}
            defaultOpen={index === 0 || isActive(run.status)}
            budgetMinutes={run.startedAt != null && run.startedAt >= since ? budget : null}
          />
        ))}
      </div>
    </>
  );
}
