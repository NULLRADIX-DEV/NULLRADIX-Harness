import { fireEvent, screen, waitFor, within } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { json, problem } from '../../test/fakeApi';
import { BOARD_ID, boardServer } from '../../test/boardServer';
import { answer, group, report } from '../../test/costsFixture';
import { renderApp } from '../../test/renderApp';

const COSTS = '/api/v1/costs';

beforeEach(() => {
  vi.useFakeTimers({ toFake: ['Date'] });
  vi.setSystemTime(new Date(2026, 11, 8, 12));
});

afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
});

function serve(
  handler: (query: URLSearchParams) => Response = (q) =>
    json(200, answer(q.get('groupBy') ?? 'day')),
) {
  const { api } = boardServer();
  api.set(`GET ${COSTS}`, (request) => handler(new URL(request.url).searchParams));
  return api;
}

function queries(api: ReturnType<typeof serve>): URLSearchParams[] {
  return api.requests(`GET ${COSTS}`).map((request) => new URL(request.url).searchParams);
}

describe('CostsPage', () => {
  it('asks for the current month by day and by project, and shows totals, chart and table', async () => {
    const api = serve();
    renderApp('/costs');
    expect(await screen.findByRole('heading', { name: 'Totals' })).toBeInTheDocument();
    await screen.findByRole('cell', { name: /\$1\.10/ });

    const sent = queries(api).map((query) => Object.fromEntries(query));
    expect(sent).toContainEqual({ from: '2026-12-01', to: '2026-12-08', groupBy: 'day' });
    expect(sent).toContainEqual({ from: '2026-12-01', to: '2026-12-08', groupBy: 'project' });

    const totals = within(screen.getByRole('region', { name: 'Totals' }));
    expect(totals.getByText('$1.23')).toBeInTheDocument();
    expect(totals.getByText('12.3k')).toBeInTheDocument();
    expect(totals.getByText('4.1M')).toBeInTheDocument();
    expect(totals.getByText('Runs without cost').nextElementSibling).toHaveTextContent('1');
    expect(totals.getByText(/not billed per run/)).toBeInTheDocument();

    const chart = screen.getByRole('table', { name: 'Cost per day' });
    expect(
      within(chart).getByRole('row', { name: /7 Dec 2026\s+\$0\.83\s+4/ }),
    ).toBeInTheDocument();
    expect(screen.getByRole('radio', { name: 'This month' })).toBeChecked();
  });

  it('asks again with the grouping of a tab and keeps it in the address', async () => {
    const api = serve();
    const { router } = renderApp('/costs');
    await screen.findByRole('cell', { name: /\$1\.10/ });
    await userEvent.click(screen.getByRole('tab', { name: 'By account' }));
    expect(await screen.findByText('Main account')).toBeInTheDocument();
    expect(queries(api).some((query) => query.get('groupBy') === 'account')).toBe(true);
    expect(router.state.location.search).toBe('?by=account');

    await userEvent.click(screen.getByRole('tab', { name: 'By model' }));
    expect(await screen.findByText('fake-opus')).toBeInTheDocument();
    expect(screen.queryByText('Main account')).not.toBeInTheDocument();
  });

  it('links the ticket rows to the ticket and says when more tickets exist', async () => {
    serve();
    renderApp('/costs?by=ticket');
    const link = await screen.findByRole('link', { name: 'ARC-0001' });
    expect(link).toHaveAttribute('href', '/board?ticket=ARC-0001');
    expect(screen.getByText(/Showing the 200 most expensive tickets/)).toBeInTheDocument();
  });

  it('sends question keys to the questions page and ticket keys to their board', async () => {
    serve((query) =>
      json(200, {
        ...answer(query.get('groupBy') ?? 'day'),
        items: [
          group('ARC-0001', 'Show the board', { runs: 2, costUsd: 0.9 }),
          group('ARC-Q1', 'Which store?', { runs: 1, costUsd: 0.2 }),
        ],
      }),
    );
    renderApp('/costs?by=ticket');
    const question = await screen.findByRole('link', { name: 'ARC-Q1' });
    expect(question).toHaveAttribute('href', '/questions?question=ARC-Q1');
    expect(screen.getByRole('link', { name: 'ARC-0001' })).toHaveAttribute(
      'href',
      '/board?ticket=ARC-0001',
    );
  });

  it('opens a ticket over the board of its project', async () => {
    serve();
    const { router } = renderApp('/costs?by=ticket');
    await userEvent.click(await screen.findByRole('link', { name: 'ARC-0001' }));
    await waitFor(() => {
      expect(router.state.location.pathname).toBe('/board');
    });
    expect(router.state.location.state).toEqual({ visitBoard: BOARD_ID });
  });

  it('has a tab by team that names teams in the hint', async () => {
    const api = serve();
    renderApp('/costs');
    const user = userEvent.setup({ delay: null });
    await user.click(await screen.findByRole('tab', { name: 'By team' }));
    expect(await screen.findByText('ARC-0001')).toBeInTheDocument();
    expect(queries(api).some((query) => query.get('groupBy') === 'team')).toBe(true);
    expect(screen.getByRole('columnheader', { name: 'Team' })).toBeInTheDocument();
    expect(screen.getByText('t1')).toHaveClass('mono');
    expect(screen.getByText(/Showing the 200 most expensive teams/)).toBeInTheDocument();
    expect(screen.queryByText(/most expensive tickets/)).not.toBeInTheDocument();
  });

  it('has no hint while every ticket is shown', async () => {
    serve((query) => json(200, { ...answer(query.get('groupBy') ?? 'day'), more: false }));
    renderApp('/costs?by=ticket');
    await screen.findByRole('link', { name: 'ARC-0001' });
    expect(screen.queryByText(/Showing the 200 most expensive tickets/)).not.toBeInTheDocument();
  });

  it.each([
    [31, false],
    [61, true],
  ])('with %i days the columns touch: %s', async (count, dense) => {
    const days = Array.from({ length: count }, (_, at) =>
      group(`2026-01-${String(at + 1).padStart(2, '0')}`, 'day', { runs: 1, costUsd: 1 }),
    );
    serve((query) =>
      json(200, {
        ...answer(query.get('groupBy') ?? 'day'),
        ...(query.get('groupBy') === 'day' ? { items: days } : {}),
      }),
    );
    const { container } = renderApp('/costs');
    await screen.findByRole('heading', { name: 'Totals' });
    const plot = container.querySelector('.costs-plot');
    expect(plot?.classList.contains('dense')).toBe(dense);
  });

  it('switches the range and writes its days to the address', async () => {
    const api = serve();
    const { router } = renderApp('/costs');
    await screen.findByRole('heading', { name: 'Totals' });
    await userEvent.click(screen.getByRole('radio', { name: 'Last 30 days' }));
    await waitFor(() => {
      expect(queries(api).some((query) => query.get('from') === '2026-11-09')).toBe(true);
    });
    expect(router.state.location.search).toBe('?from=2026-11-09&to=2026-12-08');
    await userEvent.click(screen.getByRole('radio', { name: 'Today' }));
    await waitFor(() => {
      expect(queries(api).some((query) => query.get('from') === '2026-12-08')).toBe(true);
    });
  });

  it('opens the date fields for a custom range and asks for the days typed', async () => {
    const api = serve();
    const { router } = renderApp('/costs');
    await screen.findByRole('heading', { name: 'Totals' });
    await userEvent.click(screen.getByRole('radio', { name: 'Custom' }));
    const from = await screen.findByLabelText('From');
    expect(from).toHaveValue('2026-12-01');
    expect(router.state.location.search).toBe('?from=2026-12-01&to=2026-12-08&range=custom');
    fireEvent.change(from, { target: { value: '2026-11-15' } });
    await waitFor(() => {
      expect(queries(api).some((query) => query.get('from') === '2026-11-15')).toBe(true);
    });
    expect(screen.getByRole('radio', { name: 'Custom' })).toBeChecked();
  });

  it('refuses a turned range at the date fields without asking', async () => {
    const api = serve();
    renderApp('/costs?from=2026-12-05&to=2026-12-01');
    const from = await screen.findByLabelText('From');
    expect(from).toHaveAttribute('aria-invalid', 'true');
    expect(screen.getByLabelText('To')).toHaveAttribute('aria-invalid', 'true');
    expect(screen.getByText('From must not be after To.')).toBeInTheDocument();
    expect(queries(api)).toHaveLength(0);
  });

  it('refuses a range over 366 days without asking', async () => {
    const api = serve();
    renderApp('/costs?from=2025-12-01&to=2026-12-08');
    expect(await screen.findByText('A range covers at most 366 days.')).toBeInTheDocument();
    expect(queries(api)).toHaveLength(0);
  });

  it('marks the date fields when the daemon refuses the range', async () => {
    serve(() =>
      problem(422, 'costs-range-invalid', 'the range is too long (367 days, at most 366)'),
    );
    renderApp('/costs?from=2025-12-08&to=2026-12-08');
    const message = await screen.findByText('the range is too long (367 days, at most 366)');
    const from = screen.getByLabelText('From');
    expect(from).toHaveAttribute('aria-invalid', 'true');
    expect(from).toHaveAttribute('aria-describedby', message.id);
    expect(screen.getByLabelText('To')).toHaveAttribute('aria-invalid', 'true');
    expect(screen.queryByRole('button', { name: 'Try again' })).not.toBeInTheDocument();
  });

  it('marks only the field the daemon names', async () => {
    serve(() =>
      problem(422, 'costs-range-invalid', 'from is bad', [{ field: 'from', message: 'bad' }]),
    );
    renderApp('/costs?from=2025-12-08&to=2026-12-08');
    await screen.findByText('from is bad');
    expect(screen.getByLabelText('From')).toHaveAttribute('aria-invalid', 'true');
    expect(screen.getByLabelText('To')).not.toHaveAttribute('aria-invalid');
  });

  it('shows the whole history of one ticket and the way back to all tickets', async () => {
    const api = serve();
    const { router } = renderApp('/costs?ticket=ARC-0001');
    await screen.findByRole('heading', { name: 'Totals' });
    const first = queries(api)[0];
    expect(first?.get('ticketKey')).toBe('ARC-0001');
    expect(first?.has('from')).toBe(false);
    expect(screen.getByRole('radio', { name: 'All history' })).toBeChecked();
    await userEvent.click(screen.getByRole('link', { name: 'Show all tickets' }));
    await waitFor(() => {
      expect(router.state.location.search).toBe('');
    });
    expect(screen.queryByRole('radio', { name: 'All history' })).not.toBeInTheDocument();
  });

  it('says there are no runs in an empty range', async () => {
    serve(() => json(200, report()));
    renderApp('/costs');
    expect(await screen.findByText('No runs in this range')).toBeInTheDocument();
    expect(screen.queryByRole('heading', { name: 'Totals' })).not.toBeInTheDocument();
  });

  it('shows a failure with a retry', async () => {
    let fail = true;
    serve((query) =>
      fail ? problem(500, 'internal', 'broke') : json(200, answer(query.get('groupBy') ?? 'day')),
    );
    renderApp('/costs');
    expect(await screen.findByText('Could not load the costs.')).toBeInTheDocument();
    fail = false;
    await userEvent.click(screen.getByRole('button', { name: 'Try again' }));
    expect(await screen.findByRole('heading', { name: 'Totals' })).toBeInTheDocument();
  });
});
