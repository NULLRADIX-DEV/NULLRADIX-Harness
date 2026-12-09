import { QueryClientProvider } from '@tanstack/react-query';
import { render, screen } from '@testing-library/react';
import { MemoryRouter } from 'react-router';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { liveRegistry } from '../../app/liveRegistry';
import { createQueryClient } from '../../app/queryClient';
import { budget, standing } from '../../test/budgetsFixture';
import { fakeApi, json } from '../../test/fakeApi';
import { dispatcherKeys } from '../dispatcher/queries';
import { BudgetBanner } from './BudgetBanner';
import { budgetKeys } from './budgetQueries';

afterEach(() => {
  vi.useRealTimers();
});

describe('the live keys of the budgets', () => {
  it.each(['budget', 'run', 'account', 'project'])('refetches the budgets on %s', (entity) => {
    expect(liveRegistry[entity]).toContainEqual(budgetKeys.all);
  });

  it('refetches the dispatcher status when a budget changes', () => {
    expect(liveRegistry['budget']).toContainEqual(dispatcherKeys.status());
  });
});

describe('the end of a period', () => {
  const START = new Date(2026, 11, 8, 23, 59).getTime();

  function show(periodEndsAt: number) {
    vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout', 'Date'] });
    vi.setSystemTime(START);
    const api = fakeApi({
      'GET /api/v1/budgets': () =>
        json(200, {
          items: [
            budget(1, { standing: standing({ state: 'reached', percent: 100, periodEndsAt }) }),
          ],
        }),
    });
    const queryClient = createQueryClient({ retry: false });
    const invalidate = vi.spyOn(queryClient, 'invalidateQueries');
    render(
      <QueryClientProvider client={queryClient}>
        <MemoryRouter>
          <BudgetBanner />
        </MemoryRouter>
      </QueryClientProvider>,
    );
    return { api, invalidate };
  }

  it('asks the budgets and the dispatcher state again once the period is over', async () => {
    const { api, invalidate } = show(START + 60_000);
    await vi.advanceTimersByTimeAsync(0);
    expect(api.requests('GET /api/v1/budgets')).toHaveLength(1);
    expect(screen.getByText('Day budget of all runs reached (100 %)')).toBeInTheDocument();
    await vi.advanceTimersByTimeAsync(30_000);
    expect(api.requests('GET /api/v1/budgets')).toHaveLength(1);
    await vi.advanceTimersByTimeAsync(32_000);
    expect(api.requests('GET /api/v1/budgets')).toHaveLength(2);
    expect(invalidate).toHaveBeenCalledWith({ queryKey: dispatcherKeys.status() });
  });

  it('does not ask again while the period runs', async () => {
    const { api, invalidate } = show(START + 3_600_000);
    await vi.advanceTimersByTimeAsync(0);
    await vi.advanceTimersByTimeAsync(3_000_000);
    expect(api.requests('GET /api/v1/budgets')).toHaveLength(1);
    expect(invalidate).not.toHaveBeenCalled();
  });

  it('asks again soon but not in a loop when the list is already past its end', async () => {
    const { api } = show(START - 1000);
    await vi.advanceTimersByTimeAsync(0);
    expect(api.requests('GET /api/v1/budgets')).toHaveLength(1);
    await vi.advanceTimersByTimeAsync(9_000);
    expect(api.requests('GET /api/v1/budgets')).toHaveLength(1);
    await vi.advanceTimersByTimeAsync(2_000);
    expect(api.requests('GET /api/v1/budgets')).toHaveLength(2);
  });
});
