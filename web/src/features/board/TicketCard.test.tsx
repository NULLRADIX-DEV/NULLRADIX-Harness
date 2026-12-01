import { render, screen } from '@testing-library/react';
import { describe, expect, it, vi } from 'vitest';
import { cardOf, ticket } from '../../test/boardServer';
import type { Ticket } from '../tickets/queries';
import { TicketCard } from './TicketCard';

function renderCard(overrides: Partial<Ticket>) {
  render(<TicketCard ticket={cardOf(ticket(overrides))} onOpen={vi.fn()} />);
  return screen.getByRole('button');
}

describe('TicketCard theme hooks', () => {
  it('marks a blocked card with the badge classes inside the card head', () => {
    const card = renderCard({ status: 'blocked', blockedReason: 'Needs the API' });
    const badge = card.querySelector('.card-top .badge.blocked');
    expect(badge).toHaveTextContent('Blocked');
  });

  it('marks a waiting card with the waiting badge class', () => {
    const card = renderCard({ waiting: true, dependsOpen: ['ARC-0002'] });
    expect(card.querySelector('.card-top .badge.waiting')).toHaveTextContent('waits on ARC-0002');
    expect(card.querySelector('.badge.blocked')).toBeNull();
  });

  it('marks an urgent card with the priority class', () => {
    const card = renderCard({ priority: 'urgent' });
    expect(card.querySelector('.badge.prio-urgent')).toHaveTextContent('Urgent');
  });

  it('marks the step bar complete only when every step is done', () => {
    const done = renderCard({ stepsDone: 3, stepsTotal: 3 });
    expect(done.querySelector('.card-steps-fill')).toHaveClass('complete');
    done.remove();
    const partly = renderCard({ stepsDone: 1, stepsTotal: 3 });
    expect(partly.querySelector('.card-steps-fill')).not.toHaveClass('complete');
  });

  it('marks a high priority card with the priority class', () => {
    const card = renderCard({ priority: 'high' });
    expect(card.querySelector('.badge.prio-high')).toBeInTheDocument();
  });
});
