import { chipText, needsPerson } from './labels';
import type { TeamCard } from './queries';
import './teams.css';

// The team of a ticket on its card; red when it waits for a person, with the reason as title.
export function TeamChip({ card, id }: { card: TeamCard; id: string }) {
  if (card.state === 'stopped') return null;
  const trimmed = card.holdReason?.trim();
  const reason = trimmed === '' ? undefined : trimmed;
  const text = chipText(card);
  return (
    <span
      id={id}
      className={needsPerson(card.state) ? 'card-team card-team-red' : 'card-team'}
      data-state={card.state}
      title={reason}
      {...(reason ? { 'aria-label': `${text}: ${reason}` } : {})}
    >
      {text}
    </span>
  );
}
