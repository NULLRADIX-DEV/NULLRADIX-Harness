import type { MouseEvent } from 'react';
import { chipOf } from './format';
import type { CardEstimate } from './queries';
import './estimates.css';

// The estimate on a card: a chip that opens the estimate, or none for a ticket without one.
export function EstimateChip({
  estimate,
  status,
  onOpen,
}: {
  estimate: CardEstimate | null | undefined;
  status: string;
  onOpen: () => void;
}) {
  const chip = chipOf(estimate, status);
  if (chip === null) return null;
  const classes = ['badge', chip.tone === 'neutral' ? '' : chip.tone, 'card-estimate']
    .filter(Boolean)
    .join(' ');
  return (
    <button
      type="button"
      className={classes}
      title={chip.title}
      aria-haspopup="dialog"
      aria-label={chip.label.startsWith('Estimat') ? chip.label : `Estimate ${chip.label}`}
      data-state={estimate?.state}
      data-over-budget={estimate?.overBudget ? 'true' : undefined}
      onClick={(event: MouseEvent) => {
        // the footer around it opens the ticket
        event.stopPropagation();
        onOpen();
      }}
    >
      {chip.label}
    </button>
  );
}
