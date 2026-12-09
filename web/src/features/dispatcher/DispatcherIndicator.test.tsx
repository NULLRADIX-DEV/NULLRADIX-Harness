import { render, screen, waitFor } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { MemoryRouter, useLocation } from 'react-router';
import { describe, expect, it, vi } from 'vitest';
import { AppProviders } from '../../app/providers';
import { createQueryClient } from '../../app/queryClient';
import { liveRegistry } from '../../app/liveRegistry';
import { statusDto } from '../../test/dispatcherFixture';
import { fakeApi, json, problem } from '../../test/fakeApi';
import { gate } from '../../test/gate';
import { DispatcherIndicator } from './DispatcherIndicator';
import { LateFailureProvider } from './lateFailure';
import { dispatcherKeys } from './queries';
import type { DispatcherPhase } from './statusQueries';

function renderIndicator(handlers: Parameters<typeof fakeApi>[0] = {}) {
  const api = fakeApi(handlers);
  render(
    <AppProviders queryClient={createQueryClient({ retry: false })}>
      <MemoryRouter>
        <LateFailureProvider>
          <DispatcherIndicator />
        </LateFailureProvider>
        <LocationProbe />
      </MemoryRouter>
    </AppProviders>,
  );
  return api;
}

function LocationProbe() {
  return <output aria-label="Address">{useLocation().pathname}</output>;
}

describe('DispatcherIndicator', () => {
  it.each<[DispatcherPhase, string]>([
    ['off', 'Dispatcher: Off'],
    ['idle', 'Dispatcher: Idle'],
    ['running', 'Dispatcher: Running 1/2'],
    ['paused', 'Dispatcher: Paused'],
    ['budget', 'Dispatcher: Budget reached'],
    ['outside-window', 'Dispatcher: Outside window'],
  ])('labels the %s state', async (state, label) => {
    renderIndicator({
      'GET /api/v1/dispatcher': () =>
        json(200, statusDto({ state, active: 1, wip: 2, message: 'Because.' })),
    });
    const button = await screen.findByRole('button', { name: label });
    expect(button).toHaveAttribute('title', 'Because.');
  });

  it('names the budget in the tooltip and leads to the costs page while a budget holds the runs', async () => {
    renderIndicator({
      'GET /api/v1/dispatcher': () =>
        json(
          200,
          statusDto({
            state: 'budget',
            message: 'day budget of all runs reached (12.40 of 12.00 USD)',
          }),
        ),
    });
    const button = await screen.findByRole('button', { name: 'Dispatcher: Budget reached' });
    expect(button).toHaveAttribute('title', 'day budget of all runs reached (12.40 of 12.00 USD)');
    await userEvent.click(button);
    await userEvent.click(screen.getByRole('menuitem', { name: 'Costs and budgets' }));
    expect(screen.getByRole('status', { name: 'Address' })).toHaveTextContent('/costs');
    expect(screen.queryByRole('menu')).not.toBeInTheDocument();
  });

  it.each<DispatcherPhase>(['off', 'idle', 'running', 'paused', 'outside-window'])(
    'has no costs link in the %s state',
    async (state) => {
      renderIndicator({ 'GET /api/v1/dispatcher': () => json(200, statusDto({ state })) });
      await userEvent.click(await screen.findByRole('button', { name: /Dispatcher:/ }));
      expect(screen.getByRole('menuitem', { name: 'Overview' })).toBeInTheDocument();
      expect(screen.queryByRole('menuitem', { name: 'Costs and budgets' })).not.toBeInTheDocument();
    },
  );

  it('pauses for an hour', async () => {
    const api = renderIndicator({
      'GET /api/v1/dispatcher': () => json(200, statusDto()),
      'POST /api/v1/dispatcher/pause': () => json(200, statusDto({ state: 'paused' })),
    });
    await userEvent.click(await screen.findByRole('button', { name: /Dispatcher:/ }));
    await userEvent.click(screen.getByRole('menuitem', { name: 'Pause 1 h' }));
    await waitFor(() => {
      expect(api.requests('POST /api/v1/dispatcher/pause')).toHaveLength(1);
    });
    expect(await api.requests('POST /api/v1/dispatcher/pause')[0]?.json()).toEqual({
      minutes: 60,
    });
  });

  it('resumes a paused dispatcher', async () => {
    const api = renderIndicator({
      'GET /api/v1/dispatcher': () => json(200, statusDto({ state: 'paused' })),
      'POST /api/v1/dispatcher/resume': () => json(200, statusDto()),
    });
    await userEvent.click(await screen.findByRole('button', { name: /Dispatcher:/ }));
    await userEvent.click(screen.getByRole('menuitem', { name: 'Resume' }));
    await waitFor(() => {
      expect(api.requests('POST /api/v1/dispatcher/resume')).toHaveLength(1);
    });
  });

  it('sends no second command while one is on its way', async () => {
    const held = gate();
    renderIndicator({
      'GET /api/v1/dispatcher': () => json(200, statusDto()),
      'POST /api/v1/dispatcher/pause': async () => {
        await held.opened;
        return json(200, statusDto({ state: 'paused' }));
      },
    });
    await userEvent.click(await screen.findByRole('button', { name: /Dispatcher:/ }));
    await userEvent.click(screen.getByRole('menuitem', { name: 'Pause 1 h' }));
    await userEvent.click(screen.getByRole('button', { name: /Dispatcher:/ }));
    expect(screen.getByRole('menuitem', { name: 'Run pass now' })).toBeDisabled();
    expect(screen.getByRole('menuitem', { name: 'Overview' })).toBeEnabled();
    held.open();
    await waitFor(() => {
      expect(screen.getByRole('menuitem', { name: 'Run pass now' })).toBeEnabled();
    });
  });

  it('enables an off dispatcher', async () => {
    const api = renderIndicator({
      'GET /api/v1/dispatcher': () => json(200, statusDto({ enabled: false, state: 'off' })),
      'PATCH /api/v1/dispatcher': () => json(200, statusDto()),
    });
    await userEvent.click(await screen.findByRole('button', { name: /Dispatcher:/ }));
    await userEvent.click(screen.getByRole('menuitem', { name: 'Enable' }));
    await waitFor(() => {
      expect(api.requests('PATCH /api/v1/dispatcher')).toHaveLength(1);
    });
    expect(await api.requests('PATCH /api/v1/dispatcher')[0]?.json()).toEqual({ enabled: true });
  });

  it('runs a pass now', async () => {
    const api = renderIndicator({
      'GET /api/v1/dispatcher': () => json(200, statusDto()),
      'POST /api/v1/dispatcher/passes': () =>
        json(200, { at: 1, idle: null, started: [], queued: [], released: [], errors: [] }),
    });
    await userEvent.click(await screen.findByRole('button', { name: /Dispatcher:/ }));
    await userEvent.click(screen.getByRole('menuitem', { name: 'Run pass now' }));
    await waitFor(() => {
      expect(api.requests('POST /api/v1/dispatcher/passes')).toHaveLength(1);
    });
  });

  it('shows the error of a failed request', async () => {
    renderIndicator({
      'GET /api/v1/dispatcher': () => json(200, statusDto()),
      'POST /api/v1/dispatcher/passes': () => problem(409, 'busy', 'A pass is already running.'),
    });
    await userEvent.click(await screen.findByRole('button', { name: /Dispatcher:/ }));
    await userEvent.click(screen.getByRole('menuitem', { name: 'Run pass now' }));
    expect(await screen.findByText('A pass is already running.')).toBeInTheDocument();
  });
});

describe('the dispatcher status live keys', () => {
  it('refreshes the status on dispatcher state, run, ticket and budget changes', () => {
    for (const entity of ['dispatcher-state', 'run', 'ticket', 'budget']) {
      expect(liveRegistry[entity]).toContainEqual(dispatcherKeys.status());
    }
  });

  it('refetches the state when the pause has ended', async () => {
    vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout', 'Date'] });
    try {
      const paused = statusDto({ state: 'paused', pausedUntil: Date.now() + 60_000 });
      const api = renderIndicator({
        'GET /api/v1/dispatcher': () => json(200, paused),
      });
      await vi.advanceTimersByTimeAsync(0);
      expect(api.requests('GET /api/v1/dispatcher')).toHaveLength(1);
      await vi.advanceTimersByTimeAsync(30_000);
      expect(api.requests('GET /api/v1/dispatcher')).toHaveLength(1);
      await vi.advanceTimersByTimeAsync(31_000);
      expect(api.requests('GET /api/v1/dispatcher')).toHaveLength(2);
    } finally {
      vi.useRealTimers();
    }
  });

  it('does not poll without a pause or a window', async () => {
    vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout', 'Date'] });
    try {
      const api = renderIndicator({
        'GET /api/v1/dispatcher': () => json(200, statusDto()),
      });
      await vi.advanceTimersByTimeAsync(0);
      await vi.advanceTimersByTimeAsync(3_600_000);
      expect(api.requests('GET /api/v1/dispatcher')).toHaveLength(1);
    } finally {
      vi.useRealTimers();
    }
  });
});
