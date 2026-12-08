import { QueryClientProvider } from '@tanstack/react-query';
import { render, screen, waitFor, within } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { createQueryClient } from '../../app/queryClient';
import { INTERFACE_CACHE_KEY, INTERFACE_DEFAULTS } from '../../shared/lib/interfaceSettings';
import { cardOf, ticket } from '../../test/boardServer';
import { fakeApi, interfaceServer, json, type Handler } from '../../test/fakeApi';
import type { Account } from '../accounts/queries';
import type { ActiveWork } from '../runs/activeWork';
import type { Ticket } from '../tickets/queries';
import { TicketCard } from './TicketCard';

afterEach(() => {
  vi.restoreAllMocks();
});

const ACCOUNT_ID = '0190a0b0-0000-7000-8000-0000000000a1';

function account(): Account {
  return {
    id: ACCOUNT_ID,
    slug: 'max',
    name: 'Max Muster',
    configDir: null,
    enabled: true,
    fallback: false,
    limitFiveHour: null,
    limitWeek: null,
    kind: 'claude',
    hasRunToken: false,
    createdAt: 1,
    updatedAt: 1,
    version: 1,
  };
}

const RUN: ActiveWork = {
  source: 'run',
  id: 'r1',
  ticketKey: 'ARC-0001',
  title: null,
  kind: 'work',
  label: 'work',
  startedAt: Date.now(),
  model: null,
  accountId: ACCOUNT_ID,
};

function renderCard(
  overrides: Partial<Ticket>,
  options: {
    density?: 'compact' | 'comfortable';
    work?: ActiveWork;
    auto?: boolean;
    routes?: Record<string, Handler>;
  } = {},
) {
  const density = options.density ?? 'compact';
  const settings = interfaceServer({ density, saved: true });
  // the last answer shows from the first paint
  window.localStorage.setItem(
    INTERFACE_CACHE_KEY,
    JSON.stringify({ ...INTERFACE_DEFAULTS, density }),
  );
  fakeApi({
    ...settings.routes,
    'GET /api/v1/accounts': () => json(200, { items: [account()] }),
    ...options.routes,
  });
  const queryClient = createQueryClient({ retry: false });
  render(
    <QueryClientProvider client={queryClient}>
      <TicketCard
        ticket={cardOf(ticket(overrides))}
        onOpen={vi.fn()}
        work={options.work}
        autoLabels={options.auto ? { optInLabel: 'auto', optOutLabel: null } : null}
      />
    </QueryClientProvider>,
  );
  return screen.getByRole('article');
}

const BUSY: Partial<Ticket> = {
  priority: 'high',
  assignee: 'Ana',
  labels: ['auth', 'ui'],
  plan: 'a plan',
  handbook: 'a handbook',
  diagram: 'a diagram',
  stepsDone: 1,
  stepsTotal: 3,
};

describe('compact card', () => {
  it('hides assignee, Plan, Handbook, Diagram and the steps bar, but keeps the priority', () => {
    const card = renderCard(BUSY);
    expect(within(card).getByText('High')).toBeInTheDocument();
    expect(within(card).queryByText('@Ana')).not.toBeInTheDocument();
    for (const name of ['Plan', 'Handbook', 'Diagram']) {
      expect(within(card).queryByText(name)).not.toBeInTheDocument();
    }
    expect(within(card).queryByRole('progressbar')).not.toBeInTheDocument();
    expect(within(card).queryByText('1/3 steps')).not.toBeInTheDocument();
  });

  it('shows all of it on a comfortable card', () => {
    const card = renderCard(BUSY, { density: 'comfortable' });
    expect(within(card).getByText('@Ana')).toBeInTheDocument();
    expect(within(card).getByText('Plan')).toBeInTheDocument();
    expect(within(card).getByRole('progressbar')).toBeInTheDocument();
    expect(within(card).getByText('auth')).toBeInTheDocument();
    expect(within(card).queryByRole('button', { name: /^Labels \(/ })).not.toBeInTheDocument();
  });

  it('folds the labels behind a toggle and opens them from it', async () => {
    const user = userEvent.setup();
    const card = renderCard(BUSY);
    expect(within(card).queryByText('auth')).not.toBeInTheDocument();
    const toggle = within(card).getByRole('button', { name: 'Labels (2)' });
    expect(toggle).toHaveAttribute('aria-expanded', 'false');
    await user.click(toggle);
    expect(toggle).toHaveAttribute('aria-expanded', 'true');
    expect(within(card).getByText('auth')).toBeInTheDocument();
    expect(within(card).getByText('ui')).toBeInTheDocument();
    await user.click(toggle);
    expect(within(card).queryByText('auth')).not.toBeInTheDocument();
  });

  it('points the toggle at the labels and keeps their names in the description while folded', async () => {
    const user = userEvent.setup();
    const card = renderCard(BUSY);
    const toggle = within(card).getByRole('button', { name: 'Labels (2)' });
    const target = toggle.getAttribute('aria-controls');
    expect(target).not.toBeNull();
    expect(card.querySelector(`[id="${target ?? ''}"]`)).toContainElement(toggle);
    const open = within(card).getByRole('button', { name: /ARC-0001/ });
    expect(open).toHaveAccessibleDescription(/Labels: auth, ui/);
    await user.click(toggle);
    expect(open).not.toHaveAccessibleDescription(/Labels: auth, ui/);
  });

  it('shows no toggle on a card without labels', () => {
    const card = renderCard({ priority: 'high' });
    expect(within(card).queryByRole('button', { name: /^Labels/ })).not.toBeInTheDocument();
  });

  it('does not open the ticket from the labels toggle', async () => {
    const user = userEvent.setup();
    const onOpen = vi.fn();
    window.localStorage.setItem(
      INTERFACE_CACHE_KEY,
      JSON.stringify({ ...INTERFACE_DEFAULTS, density: 'compact' }),
    );
    fakeApi();
    render(
      <QueryClientProvider client={createQueryClient({ retry: false })}>
        <TicketCard ticket={cardOf(ticket({ labels: ['auth'] }))} onOpen={onOpen} />
      </QueryClientProvider>,
    );
    await user.click(await screen.findByRole('button', { name: 'Labels (1)' }));
    expect(onOpen).not.toHaveBeenCalled();
  });
});

describe('compact agent badge', () => {
  it('pulses the Claude mark with the account initials while a run is active', async () => {
    const card = renderCard({}, { work: RUN });
    await waitFor(() => {
      expect(card.querySelector('.card-agent-account')).toHaveTextContent('MM');
    });
    expect(card.querySelector('.card-agent-logo')).toHaveClass('active');
    expect(within(card).getByRole('button', { name: /ARC-0001/ })).toHaveAccessibleDescription(
      /Working/,
    );
    expect(card.querySelector('.running-row')).toBeNull();
  });

  it('names the account in the description, as the initials are hidden from a reader', async () => {
    const card = renderCard({}, { work: RUN });
    await waitFor(() => {
      expect(within(card).getByRole('button', { name: /ARC-0001/ })).toHaveAccessibleDescription(
        /account Max Muster/,
      );
    });
  });

  it('shows the mark without pulsing or an account for an auto ticket with no run', () => {
    const card = renderCard({ labels: ['auto'] }, { auto: true });
    expect(card.querySelector('.card-agent-logo')).not.toBeNull();
    expect(card.querySelector('.card-agent-logo')).not.toHaveClass('active');
    expect(card.querySelector('.card-agent-account')).toBeNull();
  });

  it('shows no mark without a run or an auto ticket', () => {
    const card = renderCard({});
    expect(card.querySelector('.card-agent')).toBeNull();
  });

  it('keeps the running row and no mark when comfortable', () => {
    const card = renderCard({}, { density: 'comfortable', work: RUN });
    expect(card.querySelector('.running-row')).not.toBeNull();
    expect(card.querySelector('.card-agent')).toBeNull();
  });
});
