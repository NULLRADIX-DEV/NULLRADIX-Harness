import { LEVEL_LABELS, MODE_LABELS, budgetText, differenceText, minutesText } from './format';
import type { Estimate } from './queries';
import './estimates.css';

const STATE_TEXT: Readonly<Record<Estimate['state'], string>> = {
  running: 'Estimating...',
  proposed: 'Proposed, waits for confirmation',
  confirmed: 'Confirmed',
  failed: 'The estimate could not be made',
  stale: 'Outdated: the plan changed after the estimate',
};

// The real minutes against the estimate, red once the budget is passed.
function Real({ estimate }: { estimate: Estimate }) {
  const { actualMinutes, minutes, budgetMinutes } = estimate;
  if (actualMinutes == null) return null;
  const over =
    estimate.overBudgetAt != null || (budgetMinutes != null && actualMinutes > budgetMinutes);
  const difference = minutes == null ? null : ` (${differenceText(minutes, actualMinutes)})`;
  return (
    <div>
      <dt>Real</dt>
      <dd
        className={over ? 'estimate-over' : undefined}
        data-over-budget={over ? 'true' : undefined}
      >
        {minutesText(actualMinutes)}
        {difference}
        {over && ' - over the budget'}
      </dd>
    </div>
  );
}

// What the model made of a ticket, and how it compares with the real work.
export function EstimateFacts({ estimate }: { estimate: Estimate }) {
  const level = estimate.level ?? estimate.proposedLevel;
  const mode = estimate.mode ?? estimate.proposedMode;
  const budget = budgetText(estimate);
  return (
    <dl className="db-work-list estimate-facts">
      <div>
        <dt>State</dt>
        <dd>{STATE_TEXT[estimate.state]}</dd>
      </div>
      {estimate.minutes != null && (
        <div>
          <dt>Estimated</dt>
          <dd>{minutesText(estimate.minutes)}</dd>
        </div>
      )}
      {level != null && (
        <div>
          <dt>Level</dt>
          <dd>{LEVEL_LABELS[level]}</dd>
        </div>
      )}
      {mode != null && (
        <div>
          <dt>Mode</dt>
          <dd>{mode === 'team' ? `${MODE_LABELS[mode]} recommended` : MODE_LABELS[mode]}</dd>
        </div>
      )}
      {budget !== null && (
        <div>
          <dt>Budget</dt>
          <dd>{budget}</dd>
        </div>
      )}
      <Real estimate={estimate} />
      {estimate.reason != null && estimate.reason !== '' && (
        <div>
          <dt>Reason</dt>
          <dd>{estimate.reason}</dd>
        </div>
      )}
      {estimate.split.length > 0 && (
        <div>
          <dt>Split</dt>
          <dd>
            <ol className="estimate-parts">
              {estimate.split.map((part, at) => (
                <li key={`${String(at)}:${part.title}`}>{part.title}</li>
              ))}
            </ol>
          </dd>
        </div>
      )}
      {estimate.state === 'failed' && estimate.failure != null && (
        <div>
          <dt>Failure</dt>
          <dd>{estimate.failure}</dd>
        </div>
      )}
      {estimate.confirmedBy != null && (
        <div>
          <dt>Confirmed by</dt>
          <dd>{estimate.confirmedBy}</dd>
        </div>
      )}
    </dl>
  );
}
