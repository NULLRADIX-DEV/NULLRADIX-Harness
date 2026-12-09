import { screen, waitFor, within } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { boardServer } from '../../test/boardServer';
import { arcBudget, budget, budgetServer, standing } from '../../test/budgetsFixture';
import { statusDto } from '../../test/dispatcherFixture';
import { json } from '../../test/fakeApi';
import { renderApp } from '../../test/renderApp';
import type { Budget } from './budgetQueries';

beforeEach(() => {
  vi.useFakeTimers({ toFake: ['Date'] });
  vi.setSystemTime(new Date(2026, 11, 8, 12));
});

afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
});

function alertOf(inside: HTMLElement): HTMLElement {
  const found = inside.closest<HTMLElement>('.alert');
  if (found === null) throw new Error('not inside an alert');
  return found;
}

const warning = (percent = 84) => standing({ state: 'warning', percent });
const reached = (percent = 100) => standing({ state: 'reached', percent });

function open(path: string, seed: Budget[]) {
  const { api } = boardServer();
  budgetServer(api, seed);
  api.set('GET /api/v1/dispatcher', () => json(200, statusDto()));
  return { api, ...renderApp(path) };
}

describe('BudgetBanner', () => {
  it('warns about a budget at 80 percent or more on the dashboard', async () => {
    open('/dashboard', [arcBudget(1, { period: 'day', standing: warning() })]);
    const banner = await screen.findByText('Day budget of ARC at 84 %');
    expect(banner).toBeInTheDocument();
    expect(screen.getByText('A budget is nearly used up.')).toBeInTheDocument();
    expect(screen.getByRole('link', { name: 'Open the budgets' })).toHaveAttribute(
      'href',
      '/costs',
    );
  });

  it('says new runs are held for a reached budget and lets it win over warnings', async () => {
    open('/dashboard', [
      budget(1, { period: 'month', standing: warning(90) }),
      arcBudget(2, { period: 'day', standing: reached(103) }),
    ]);
    const title = await screen.findByText('New runs are held by a budget. Release or raise it.');
    const banner = alertOf(title);
    expect(banner).toHaveClass('alert-danger');
    const lines = within(banner).getAllByRole('listitem');
    expect(lines.map((line) => line.textContent)).toEqual([
      'Day budget of ARC reached (103 %)',
      'Month budget of all runs at 90 %',
    ]);
  });

  it('is not shown for budgets that are ok or released', async () => {
    open('/costs', [
      budget(1),
      budget(2, { standing: standing({ state: 'released', percent: 120 }) }),
    ]);
    // with the list shown, the banner had its data
    const list = await screen.findByRole('list', { name: 'Budgets' });
    await waitFor(() => {
      expect(within(list).getAllByRole('listitem')).toHaveLength(2);
    });
    expect(screen.queryByText('A budget is nearly used up.')).not.toBeInTheDocument();
    expect(screen.queryByText(/New runs are held/)).not.toBeInTheDocument();
  });

  it('shows at most three lines and counts the rest', async () => {
    open('/dashboard', [
      budget(1, { period: 'day', standing: reached(100) }),
      budget(2, { period: 'month', standing: reached(100) }),
      arcBudget(3, { period: 'day', standing: warning(81) }),
      arcBudget(4, { period: 'month', standing: warning(82) }),
      budget(5, { scope: 'account', accountName: 'Main', standing: warning(83) }),
    ]);
    const title = await screen.findByText('New runs are held by a budget. Release or raise it.');
    const lines = within(alertOf(title)).getAllByRole('listitem');
    expect(lines).toHaveLength(4);
    expect(lines[3]).toHaveTextContent('and 2 more');
  });

  it('has no link on the costs page itself and sits above the list', async () => {
    open('/costs', [budget(1, { standing: reached() })]);
    const title = await screen.findByText('New runs are held by a budget. Release or raise it.');
    expect(title).toBeInTheDocument();
    expect(screen.queryByRole('link', { name: 'Open the budgets' })).not.toBeInTheDocument();
    expect(screen.getByRole('list', { name: 'Budgets' })).toBeInTheDocument();
  });

  it('opens the costs page from the dashboard banner', async () => {
    const { router } = open('/dashboard', [budget(1, { standing: reached() })]);
    await userEvent.click(await screen.findByRole('link', { name: 'Open the budgets' }));
    await waitFor(() => {
      expect(router.state.location.pathname).toBe('/costs');
    });
  });
});
