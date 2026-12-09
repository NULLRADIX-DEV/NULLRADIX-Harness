import { act, screen } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { FakeEventSource } from '../../test/eventSource';
import {
  fakeApi,
  interfaceServer,
  json,
  problem,
  signedIn,
  signedOut,
  type Handler,
} from '../../test/fakeApi';
import { renderApp } from '../../test/renderApp';
import { SESSION_RECHECK_MS } from './queries';

const gateHeading = { level: 1, name: 'Open NULLRADIX from your terminal' } as const;

describe('session gate', () => {
  afterEach(() => {
    vi.useRealTimers();
  });

  it('asks for nullradix open while the daemon answers 401', async () => {
    fakeApi({ 'GET /api/v1/auth/me': signedOut });
    renderApp('/board');
    expect(await screen.findByRole('heading', gateHeading)).toBeInTheDocument();
    expect(screen.getByText('nullradix open')).toBeInTheDocument();
    expect(screen.queryByRole('navigation', { name: 'Main navigation' })).not.toBeInTheDocument();
    expect(await screen.findByText('Daemon running, version 0.1.0')).toBeInTheDocument();
    expect(FakeEventSource.instances).toHaveLength(0);
  });

  it('shows the shell and opens the change stream with a session', async () => {
    fakeApi();
    renderApp('/board');
    expect(await screen.findByRole('heading', { level: 1, name: 'Board' })).toBeInTheDocument();
    await screen.findByText('Daemon running, version 0.1.0');
    expect(FakeEventSource.latest().url).toBe('/api/v1/events');
    expect(screen.queryByRole('heading', gateHeading)).not.toBeInTheDocument();
  });

  it('shows the shell when the daemon cannot be reached', async () => {
    fakeApi({ 'GET /api/v1/auth/me': () => json(503, 'down') });
    renderApp('/board');
    expect(await screen.findByRole('heading', { level: 1, name: 'Board' })).toBeInTheDocument();
    expect(FakeEventSource.instances).toHaveLength(0);
  });

  it('falls back to the gate when another request answers 401', async () => {
    let sessionChecks = 0;
    const api = fakeApi({
      'GET /api/v1/auth/me': (request) => {
        sessionChecks += 1;
        return sessionChecks === 1 ? signedIn(request) : signedOut(request);
      },
      'GET /api/v1/projects': () => problem(401, 'session-invalid', 'session expired'),
    });
    renderApp('/settings#projects');
    expect(await screen.findByRole('heading', gateHeading)).toBeInTheDocument();
    expect(api.requests('GET /api/v1/auth/me')).toHaveLength(2);
  });

  // The get started guide of the sidebar is hidden, so the counts are those of the page alone.
  function gatedBehindA401(settings: Parameters<typeof interfaceServer>[0]) {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    // A slow answer lets a recheck render while it runs.
    const slowSignedOut: Handler = (request) =>
      new Promise((resolve) => {
        setTimeout(() => {
          resolve(signedOut(request));
        }, 20);
      });
    return fakeApi({
      ...interfaceServer(settings).routes,
      'GET /api/v1/auth/me': slowSignedOut,
      'GET /api/v1/boards': () => problem(401, 'credentials-missing', 'sign in first'),
    });
  }

  it('stays on the gate while the page behind it answers 401 too', async () => {
    const api = gatedBehindA401({ setupDismissed: true });
    renderApp('/board');
    await screen.findByRole('heading', gateHeading);

    await act(() => vi.advanceTimersByTimeAsync(SESSION_RECHECK_MS + 100));

    expect(screen.getByRole('heading', gateHeading)).toBeInTheDocument();
    expect(api.requests('GET /api/v1/boards').length).toBeLessThanOrEqual(1);
    expect(api.requests('GET /api/v1/auth/me').length).toBeLessThanOrEqual(3);
  });

  it('asks no more than once for each reading of the get started guide behind the gate', async () => {
    const api = gatedBehindA401({ setupDismissed: false });
    renderApp('/board');
    await screen.findByRole('heading', gateHeading);

    await act(() => vi.advanceTimersByTimeAsync(SESSION_RECHECK_MS + 100));

    expect(screen.getByRole('heading', gateHeading)).toBeInTheDocument();
    // the page asks for the boards once, and the guide joins it once
    expect(api.requests('GET /api/v1/boards').length).toBeLessThanOrEqual(2);
    expect(api.requests('GET /api/v1/accounts').length).toBeLessThanOrEqual(1);
    expect(api.requests('GET /api/v1/plugin').length).toBeLessThanOrEqual(1);
    // each refused reading of the boards asks who is signed in
    expect(api.requests('GET /api/v1/auth/me').length).toBeLessThanOrEqual(4);
  });

  it('keeps checking after an error and opens the stream once the daemon answers', async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    let sessionChecks = 0;
    fakeApi({
      'GET /api/v1/auth/me': (request) => {
        sessionChecks += 1;
        return sessionChecks === 1 ? json(503, 'down') : signedIn(request);
      },
    });
    renderApp('/board');
    await screen.findByRole('heading', { level: 1, name: 'Board' });
    expect(FakeEventSource.instances).toHaveLength(0);

    await act(() => vi.advanceTimersByTimeAsync(SESSION_RECHECK_MS));

    expect(sessionChecks).toBe(2);
    expect(FakeEventSource.latest().url).toBe('/api/v1/events');
  });

  it('shows the gate and closes the stream when the stream fails after the session ended', async () => {
    const api = fakeApi();
    renderApp('/board');
    await screen.findByRole('heading', { level: 1, name: 'Board' });
    await vi.waitFor(() => {
      expect(FakeEventSource.instances).toHaveLength(1);
    });
    const source = FakeEventSource.latest();

    api.set('GET /api/v1/auth/me', signedOut);
    act(() => {
      source.fail();
    });

    expect(await screen.findByRole('heading', gateHeading)).toBeInTheDocument();
    expect(source.readyState).toBe(FakeEventSource.CLOSED);
    expect(
      FakeEventSource.instances.filter((item) => item.readyState !== FakeEventSource.CLOSED),
    ).toHaveLength(0);
  });
});
