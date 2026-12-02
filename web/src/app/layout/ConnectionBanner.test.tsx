import { QueryClient } from '@tanstack/react-query';
import { act, render, renderHook, screen } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { ChangeStreamConnection, OFFLINE_AFTER_FAILURES } from '../../shared/live/connection';
import {
  setConnectionState,
  setRetryHandler,
  useConnectionState,
} from '../../shared/live/connectionState';
import { FakeEventSource } from '../../test/eventSource';
import { fakeApi } from '../../test/fakeApi';
import { renderApp } from '../../test/renderApp';
import { ConnectionBanner } from './ConnectionBanner';

function track() {
  const states: string[] = [];
  const connection = new ChangeStreamConnection({
    queryClient: new QueryClient(),
    registry: {},
    onState: (state) => {
      states.push(state);
      setConnectionState(state);
    },
  });
  connection.open();
  return { connection, states };
}

function failTimes(count: number) {
  for (let attempt = 0; attempt < count; attempt += 1) {
    act(() => {
      FakeEventSource.latest().fail();
      vi.advanceTimersByTime(30_000);
    });
  }
}

describe('connection state', () => {
  beforeEach(() => {
    vi.useFakeTimers();
    setConnectionState('connecting');
  });
  afterEach(() => {
    vi.useRealTimers();
    setRetryHandler(null);
  });

  it('goes live, reconnecting, offline and back to live', () => {
    const { result } = renderHook(() => useConnectionState());
    const { connection, states } = track();
    expect(connection.state).toBe('connecting');
    act(() => {
      FakeEventSource.latest().open();
    });
    expect(result.current).toBe('live');
    failTimes(1);
    expect(result.current).toBe('reconnecting');
    failTimes(3);
    expect(result.current).toBe('offline');
    act(() => {
      FakeEventSource.latest().open();
    });
    expect(result.current).toBe('live');
    expect(states).toEqual(['live', 'reconnecting', 'offline', 'live']);
    connection.close();
  });

  it('retries at once and shows reconnecting until the stream opens', () => {
    const { connection } = track();
    failTimes(4);
    expect(connection.state).toBe('offline');
    const before = FakeEventSource.instances.length;
    act(() => {
      connection.retry();
    });
    expect(FakeEventSource.instances).toHaveLength(before + 1);
    expect(connection.state).toBe('reconnecting');
    connection.close();
  });
});

describe('the app while the daemon is gone', () => {
  beforeEach(() => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    setConnectionState('connecting');
  });
  afterEach(() => {
    vi.useRealTimers();
    setRetryHandler(null);
  });

  it('keeps the stream and shows Offline when the session check cannot reach it', async () => {
    const api = fakeApi();
    renderApp('/sessions');
    await screen.findByRole('heading', { name: 'Sessions' });
    act(() => {
      FakeEventSource.latest().open();
    });
    api.set('GET /api/v1/auth/me', () => Promise.reject(new TypeError('Failed to fetch')));
    for (let attempt = 0; attempt < OFFLINE_AFTER_FAILURES; attempt += 1) {
      act(() => {
        FakeEventSource.latest().fail();
      });
      await act(async () => {
        await vi.advanceTimersByTimeAsync(30_000);
      });
    }
    expect(screen.getByTestId('connection-banner')).toHaveTextContent('Offline');
  });
});

describe('ConnectionBanner', () => {
  afterEach(() => {
    setRetryHandler(null);
    setConnectionState('connecting');
  });

  it('is silent when live, amber when reconnecting and offers Retry when offline', async () => {
    const retry = vi.fn();
    setRetryHandler(retry);
    render(<ConnectionBanner />);
    const region = screen.getByTestId('connection-banner');
    expect(region).toHaveAttribute('aria-live', 'polite');
    act(() => {
      setConnectionState('live');
    });
    expect(region).toBeEmptyDOMElement();
    act(() => {
      setConnectionState('reconnecting');
    });
    expect(region).toHaveTextContent('Reconnecting...');
    act(() => {
      setConnectionState('offline');
    });
    expect(region).toHaveTextContent('Offline');
    await userEvent.click(screen.getByRole('button', { name: 'Retry' }));
    expect(retry).toHaveBeenCalledOnce();
  });
});
