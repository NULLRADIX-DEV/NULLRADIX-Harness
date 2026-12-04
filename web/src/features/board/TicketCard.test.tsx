import { cleanup, fireEvent, render, screen } from '@testing-library/react';
import { describe, expect, it, vi } from 'vitest';
import { cardOf, ticket } from '../../test/boardServer';
import { ToastProvider } from '../../shared/ui/Toast';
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

  const HELD = 'Run "merge" holds ARC-0001; it cannot be dragged until that has ended';

  it('is held in place by its run: no drag, no Shift+Arrow move, a tooltip names the run', () => {
    const onMove = vi.fn();
    render(<TicketCard ticket={cardOf(ticket())} onOpen={vi.fn()} onMove={onMove} work={work} />);
    const card = screen.getByRole('article');
    expect(card).toHaveAttribute('draggable', 'false');
    expect(card).toHaveAttribute('aria-roledescription', 'card');
    fireEvent.keyDown(card, { key: 'ArrowRight', shiftKey: true });
    expect(onMove).not.toHaveBeenCalled();
    expect(screen.getByText('Merging').closest('.running-row')).toHaveAttribute('title', HELD);
  });

  it('puts the hold into the accessible description of a held card', () => {
    render(<TicketCard ticket={cardOf(ticket())} onOpen={vi.fn()} onMove={vi.fn()} work={work} />);
    expect(screen.getByRole('button', { name: /ARC-0001/ })).toHaveAccessibleDescription(
      /Run "merge" holds ARC-0001; it cannot be dragged until that has ended/,
    );
  });

  it('announces why Shift+Arrow does nothing on a held card', async () => {
    render(
      <ToastProvider>
        <TicketCard ticket={cardOf(ticket())} onOpen={vi.fn()} onMove={vi.fn()} work={work} />
      </ToastProvider>,
    );
    fireEvent.keyDown(screen.getByRole('article'), { key: 'ArrowRight', shiftKey: true });
    expect(await screen.findByText(HELD, { selector: '.toast-message' })).toBeInTheDocument();
  });

  it('is not held by an interactive session: it shows the marker and still moves', () => {
    const onMove = vi.fn();
    const session: ActiveWork = { ...work, source: 'session', kind: 'work', label: 'Login' };
    render(
      <TicketCard ticket={cardOf(ticket())} onOpen={vi.fn()} onMove={onMove} work={session} />,
    );
    const card = screen.getByRole('article');
    expect(card).toHaveClass('is-running');
    expect(screen.getByText('Working')).toBeInTheDocument();
    expect(card).toHaveAttribute('draggable', 'true');
    expect(card).toHaveAttribute('aria-roledescription', 'draggable card');
    expect(card.querySelector('.running-row')).not.toHaveAttribute('title');
    expect(screen.getByRole('button', { name: /ARC-0001/ })).not.toHaveAccessibleDescription(
      /cannot be dragged/,
    );
    fireEvent.keyDown(card, { key: 'ArrowRight', shiftKey: true });
    expect(onMove).toHaveBeenCalledWith(expect.objectContaining({ key: 'ARC-0001' }), 'planned');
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

describe('TicketCard auto marker', () => {
  const OPT = { optInLabel: 'auto', optOutLabel: 'manual' };

  it('shows the icon with its title for an Auto ticket and lists it in the description', () => {
    render(
      <TicketCard
        ticket={cardOf(ticket({ labels: ['auto'] }))}
        onOpen={vi.fn()}
        autoLabels={OPT}
      />,
    );
    expect(screen.getByTitle('Runs on its own')).toHaveClass('card-auto');
    expect(screen.getByRole('button', { name: /ARC-0001/ })).toHaveAccessibleDescription(
      /^Runs on its own/,
    );
  });

  it('shows no icon for a Manual ticket, and none when the labels are not known', () => {
    render(<TicketCard ticket={cardOf(ticket())} onOpen={vi.fn()} autoLabels={OPT} />);
    expect(screen.queryByTitle('Runs on its own')).not.toBeInTheDocument();
    cleanup();
    render(<TicketCard ticket={cardOf(ticket({ labels: ['auto'] }))} onOpen={vi.fn()} />);
    expect(screen.queryByTitle('Runs on its own')).not.toBeInTheDocument();
  });
});
