import { cleanup, fireEvent, render, screen } from '@testing-library/react';
import { describe, expect, it, vi } from 'vitest';
import { cardOf, ticket } from '../../test/boardServer';
import type { ActiveWork } from '../runs/activeWork';
import type { Ticket } from '../tickets/queries';
import { TicketCard } from './TicketCard';

function renderCard(overrides: Partial<Ticket>) {
  render(<TicketCard ticket={cardOf(ticket(overrides))} onOpen={vi.fn()} />);
  return screen.getByRole('article');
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
    cleanup();
    const partly = renderCard({ stepsDone: 1, stepsTotal: 3 });
    expect(partly.querySelector('.card-steps-fill')).not.toHaveClass('complete');
  });

  it('marks a high priority card with the priority class', () => {
    const card = renderCard({ priority: 'high' });
    expect(card.querySelector('.badge.prio-high')).toBeInTheDocument();
  });
});

describe('TicketCard running marker', () => {
  const work: ActiveWork = {
    source: 'run',
    id: 'r1',
    ticketKey: 'ARC-0001',
    title: null,
    kind: 'merge',
    label: 'merge',
    startedAt: Date.now() - 252_000,
    model: null,
    accountId: null,
  };

  it('shows kind and elapsed time as text and an accent class', () => {
    render(<TicketCard ticket={cardOf(ticket())} onOpen={vi.fn()} work={work} />);
    const card = screen.getByRole('article');
    expect(card).toHaveClass('is-running');
    expect(screen.getByText('Merging')).toBeInTheDocument();
    expect(screen.getByText(/^[45]m \d\ds$/)).toBeInTheDocument();
    expect(card.querySelector('.running-dot')).toHaveAttribute('aria-hidden', 'true');
  });

  it('is held in place by its run: no drag, no Shift+Arrow move, a tooltip names the run', () => {
    const onMove = vi.fn();
    render(<TicketCard ticket={cardOf(ticket())} onOpen={vi.fn()} onMove={onMove} work={work} />);
    expect(screen.getByRole('article')).toHaveAttribute('draggable', 'false');
    fireEvent.keyDown(screen.getByRole('article'), { key: 'ArrowRight', shiftKey: true });
    expect(onMove).not.toHaveBeenCalled();
    expect(screen.getByText('Merging').closest('.running-row')).toHaveAttribute(
      'title',
      'Run "merge" holds ARC-0001; it cannot be moved until that has ended',
    );
  });

  it('drags a card without active work', () => {
    render(<TicketCard ticket={cardOf(ticket())} onOpen={vi.fn()} onMove={vi.fn()} />);
    expect(screen.getByRole('article')).toHaveAttribute('draggable', 'true');
  });

  it('shows nothing without active work', () => {
    render(<TicketCard ticket={cardOf(ticket())} onOpen={vi.fn()} />);
    expect(screen.getByRole('article')).not.toHaveClass('is-running');
    expect(screen.queryByText('Merging')).not.toBeInTheDocument();
  });
});
