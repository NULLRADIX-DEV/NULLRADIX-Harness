import { useQuery } from '@tanstack/react-query';
import { Link } from 'react-router';
import { formatCost } from '../dashboard/format';
import { formatTokens } from '../runs/format';
import { formatRuns } from './format';
import { costsQuery, type CostTotals } from './queries';
import './costs.css';

// Input and output tokens, as the run lines count them; the cache shows in the title.
function tokenText(totals: CostTotals): { text: string; title: string } {
  const text = `${formatTokens(totals.inputTokens + totals.outputTokens)} in/out tokens`;
  const title = [
    `${String(totals.inputTokens)} input`,
    `${String(totals.outputTokens)} output`,
    `${String(totals.cacheReadTokens)} cache read`,
    `${String(totals.cacheWriteTokens)} cache write`,
  ].join(', ');
  return { text, title };
}

// What all runs of a ticket cost, by model; nothing while it has no runs.
export function TicketCost({ ticketKey }: { ticketKey: string }) {
  const { status, data } = useQuery(costsQuery({ groupBy: 'model', ticketKey }));
  if (status === 'pending') return null;
  if (status === 'error') return <p className="muted">Could not load the cost.</p>;
  if (data.total.runs === 0) return null;
  const { total } = data;
  const tokens = tokenText(total);
  return (
    <section className="ticket-cost" aria-label="Cost of the ticket">
      <p className="ticket-cost-total">
        <strong className="mono">{formatCost(total.costUsd)}</strong>
        <span className="mono" title={tokens.title}>
          {tokens.text}
        </span>
        <span>{`${formatRuns(total.runs)} ${total.runs === 1 ? 'run' : 'runs'}`}</span>
        <Link
          to={{ pathname: '/costs', search: `?ticket=${encodeURIComponent(ticketKey)}` }}
          aria-label={`Costs of ${ticketKey}`}
        >
          Costs
        </Link>
      </p>
      {data.items.length > 1 && (
        <ul className="ticket-cost-models muted">
          {data.items.map((model) => (
            <li key={model.key} title={tokenText(model).title}>
              <span className="mono">{model.label}</span>
              <span className="mono">{formatCost(model.costUsd)}</span>
              <span className="mono">{tokenText(model).text}</span>
            </li>
          ))}
        </ul>
      )}
    </section>
  );
}
