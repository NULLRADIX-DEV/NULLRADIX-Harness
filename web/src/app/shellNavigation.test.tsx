import { act, render, screen } from '@testing-library/react';
import { RouterProvider, createMemoryRouter, useBlocker } from 'react-router';
import { afterEach, describe, expect, it } from 'vitest';
import { OPEN_EVENT, followShell } from './shellNavigation';

function Guarded() {
  const blocker = useBlocker(true);
  return <p>{blocker.state === 'blocked' ? 'asked before leaving' : 'editing'}</p>;
}

function setUp() {
  const router = createMemoryRouter(
    [
      { path: '/edit', element: <Guarded /> },
      { path: '/free', element: <p>free</p> },
      { path: '/board', element: <p>board</p> },
    ],
    { initialEntries: ['/free'] },
  );
  stop = followShell(router);
  render(<RouterProvider router={router} />);
  return router;
}

function ask(detail: unknown) {
  act(() => {
    window.dispatchEvent(new CustomEvent(OPEN_EVENT, { detail }));
  });
}

let stop: (() => void) | undefined;

afterEach(() => {
  stop?.();
});

describe('followShell', () => {
  it('opens the page the shell asks for', async () => {
    const router = setUp();
    ask('/board?new=1');
    expect(await screen.findByText('board')).toBeInTheDocument();
    expect(router.state.location.search).toBe('?new=1');
  });

  it('asks the guard of a page with unsaved input before leaving it', async () => {
    const router = setUp();
    await act(() => router.navigate('/edit'));
    ask('/board');
    expect(await screen.findByText('asked before leaving')).toBeInTheDocument();
    expect(router.state.location.pathname).toBe('/edit');
  });

  it('ignores addresses outside the app', () => {
    const router = setUp();
    for (const detail of ['https://example.com/', '//example.com/x', 'board', 7, null]) {
      ask(detail);
    }
    expect(router.state.location.pathname).toBe('/free');
  });

  it('stops listening when told to', () => {
    const router = setUp();
    stop?.();
    ask('/board');
    expect(router.state.location.pathname).toBe('/free');
  });
});
