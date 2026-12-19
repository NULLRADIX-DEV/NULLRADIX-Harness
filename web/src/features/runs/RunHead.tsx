import {
  formatCost,
  formatTokens,
  runDuration,
  runModel,
  runOutcome,
  runTitle,
  totalTokens,
} from './format';
import { Badge } from '../../shared/ui/Badge';
import { minutesText, passedBudget } from '../estimates/format';
import { roleLabel } from '../teams/labels';
import type { Run } from './queries';

// Badge, title and muted facts of a run; the content of its disclosure button.
export function RunHead({
  run,
  now,
  budgetMinutes = null,
}: {
  run: Run;
  now: number;
  budgetMinutes?: number | null;
}) {
  const outcome = runOutcome(run);
  const profile = run.dispatch?.profile;
  const usage = run.result?.usage;
  const tokens = totalTokens(usage);
  const facts = [
    runDuration(run, now),
    runModel(run),
    usage?.costUsd != null ? formatCost(usage.costUsd) : null,
    tokens !== null ? `${formatTokens(tokens)} tokens` : null,
  ].filter((fact): fact is string => fact !== null);
  const budget = run.dispatch?.kind === 'work' ? budgetMinutes : null;
  const over =
    budget !== null &&
    run.startedAt != null &&
    passedBudget(budget, (run.finishedAt ?? now) - run.startedAt);
  return (
    <>
      <span className={`run-status run-tone-${outcome.tone}`}>{outcome.label}</span>
      <span className="run-title">{runTitle(run)}</span>
      {run.team && (
        <Badge size="sm" tone="accent" title="Seat in the team of the ticket">
          {roleLabel(run.team)}
        </Badge>
      )}
      {profile && (
        <Badge size="sm" tone={profile.agent === 'codex' ? 'accent' : 'neutral'}>
          {profile.agent === 'codex' ? 'Codex' : 'Claude'}
        </Badge>
      )}
      {profile?.fallbackFrom && <Badge size="sm">{`fallback from ${profile.fallbackFrom}`}</Badge>}
      {facts.length > 0 && <span className="muted run-facts">{facts.join(' \u00b7 ')}</span>}
      {budget !== null && (
        <span
          className={over ? 'muted run-facts run-budget-over' : 'muted run-facts'}
          data-over-budget={over ? 'true' : undefined}
          title="The time of this run against the budget. The ticket is over budget when all its runs together pass it."
        >
          {`budget ${minutesText(budget)}`}
        </span>
      )}
    </>
  );
}
