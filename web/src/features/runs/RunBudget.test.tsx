import { QueryClientProvider } from '@tanstack/react-query';
import { render, screen, within } from '@testing-library/react';
import { describe, expect, it } from 'vitest';
import { createQueryClient } from '../../app/queryClient';
import { ESTIMATE_URL, confirmed } from '../../test/estimateFixture';
import { fakeApi, json } from '../../test/fakeApi';
import { dispatchRun } from '../../test/runFixtures';
import type { Run } from './queries';
import { runChips } from './format';
import { RunHead } from './RunHead';
import { TicketRuns } from './TicketRuns';

const KEY = 'ARC-0001';
const MINUTE = 60_000;

function head(finishedMinutes: number, budgetMinutes: number | null) {
  const run = dispatchRun({ startedAt: 0, finishedAt: finishedMinutes * MINUTE });
  render(<RunHead run={run} now={0} budgetMinutes={budgetMinutes} />);
}

describe('the budget in the head of a run', () => {
  it('shows the budget of a work run', () => {
    head(30, 40);
    const budget = screen.getByText('budget 40m');
    expect(budget).not.toHaveClass('run-budget-over');
    expect(budget).not.toHaveAttribute('data-over-budget');
  });

  it('turns red when the run took longer than the budget', () => {
    head(41, 40);
    const budget = screen.getByText('budget 40m');
    expect(budget).toHaveClass('run-budget-over');
    expect(budget).toHaveAttribute('data-over-budget', 'true');
  });

  it('stays calm exactly at the budget', () => {
    head(40, 40);
    expect(screen.getByText('budget 40m')).not.toHaveClass('run-budget-over');
  });

  it('shows no budget without an estimate', () => {
    head(30, null);
    expect(screen.queryByText(/^budget/)).toBeNull();
  });

  it('shows no budget on a run that is no work run', () => {
    const run = dispatchRun({
      startedAt: 0,
      finishedAt: 5 * MINUTE,
      dispatch: { ...dispatchRun().dispatch, kind: 'plan' } as NonNullable<Run['dispatch']>,
    });
    render(<RunHead run={run} now={0} budgetMinutes={40} />);
    expect(screen.queryByText(/^budget/)).toBeNull();
  });

  it('keeps the budget out of the settings chips', () => {
    expect(runChips(dispatchRun().dispatch).join(' ')).not.toContain('budget');
  });
});

describe('the runs of a ticket with an estimate', () => {
  function runs(finishedMinutes: number, startedAt = 10_000) {
    fakeApi({
      'GET /api/v1/runs': () =>
        json(200, {
          items: [dispatchRun({ startedAt, finishedAt: startedAt + finishedMinutes * MINUTE })],
        }),
      [`GET ${ESTIMATE_URL(KEY)}`]: () => json(200, confirmed({ budgetMinutes: 40 })),
    });
    render(
      <QueryClientProvider client={createQueryClient({ retry: false })}>
        <TicketRuns ticketKey={KEY} />
      </QueryClientProvider>,
    );
  }

  it('shows an over-budget work run in red', async () => {
    runs(55);

    const run = await screen.findByRole('region', { name: /^Run / });
    expect(await within(run).findByText('budget 40m')).toHaveClass('run-budget-over');
  });

  it('holds no run from before the confirmation to the budget', async () => {
    runs(55, 1);

    const run = await screen.findByRole('region', { name: /^Run / });
    await within(run).findByText(/Work run/);
    expect(within(run).queryByText(/^budget/)).toBeNull();
  });

  it('keeps a run within its budget calm', async () => {
    runs(20);

    const run = await screen.findByRole('region', { name: /^Run / });
    expect(await within(run).findByText('budget 40m')).not.toHaveClass('run-budget-over');
  });
});
