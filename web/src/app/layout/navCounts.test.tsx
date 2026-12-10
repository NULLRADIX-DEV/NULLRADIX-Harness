import { focusManager } from '@tanstack/react-query';
import { act, screen, waitFor } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { docKeys } from '../../features/docs/queries';
import { boardServer } from '../../test/boardServer';
import { BOARD_ID, LIST, doc, docsServer } from '../../test/docsServer';
import { json } from '../../test/fakeApi';
import { renderApp } from '../../test/renderApp';
import { COUNT_CAP, formatCount } from './navCounts';

function inboxOf(total: number, question = 0) {
  return json(200, { counts: { question }, items: [], orderVersion: 1, total });
}

describe('formatCount', () => {
  it('caps large counts', () => {
    expect(formatCount(7)).toBe('7');
    expect(formatCount(COUNT_CAP)).toBe('99');
    expect(formatCount(120)).toBe('99+');
  });
});

describe('nav counts', () => {
  it('hides a zero count and keeps the link name', async () => {
    const { api } = boardServer();
    api.set('GET /api/v1/me/inbox', () => inboxOf(0));
    renderApp('/dashboard');
    const link = await screen.findByRole('link', { name: 'Inbox' });
    await waitFor(() => {
      expect(api.requests('GET /api/v1/me/inbox')).not.toHaveLength(0);
    });
    expect(link.querySelector('.nav-count')).toBeNull();
    expect(link).not.toHaveAttribute('aria-describedby');
  });

  it('shows the inbox total and describes it without changing the name', async () => {
    const { api } = boardServer();
    api.set('GET /api/v1/me/inbox', () => inboxOf(7));
    renderApp('/dashboard');
    const link = await screen.findByRole('link', { name: 'Inbox' });
    await waitFor(() => {
      expect(link.querySelector('.nav-count')).toHaveTextContent('7');
    });
    expect(link).toHaveAccessibleDescription('7 waiting');
  });

  it('caps the inbox total at 99+', async () => {
    const { api } = boardServer();
    api.set('GET /api/v1/me/inbox', () => inboxOf(120));
    renderApp('/dashboard');
    const link = await screen.findByRole('link', { name: 'Inbox' });
    await waitFor(() => {
      expect(link.querySelector('.nav-count')).toHaveTextContent('99+');
    });
  });

  it('counts the open questions from the inbox', async () => {
    const { api } = boardServer();
    api.set('GET /api/v1/me/inbox', () => inboxOf(5, 3));
    renderApp('/dashboard');
    const link = await screen.findByRole('link', { name: 'Questions' });
    await waitFor(() => {
      expect(link.querySelector('.nav-count')).toHaveTextContent('3');
    });
  });

  it('counts the proposals of memory in its nav entry', async () => {
    const { api } = boardServer();
    api.set('GET /api/v1/me/inbox', () => inboxOf(0));
    api.set('GET /api/v1/memory', () =>
      json(200, { items: [{}, {}, {}], more: false, next: null }),
    );
    renderApp('/dashboard');
    const link = await screen.findByRole('link', { name: 'Memory' });
    await waitFor(() => {
      expect(link.querySelector('.nav-count')).toHaveTextContent('3');
    });
    expect(api.requests('GET /api/v1/memory')[0]?.url).toContain('state=proposed');
  });

  it('shows 99+ when more proposals wait than a page holds', async () => {
    const { api } = boardServer();
    api.set('GET /api/v1/me/inbox', () => inboxOf(0));
    api.set('GET /api/v1/memory', () => json(200, { items: [], more: true, next: 'c' }));
    renderApp('/dashboard');
    const link = await screen.findByRole('link', { name: 'Memory' });
    await waitFor(() => {
      expect(link.querySelector('.nav-count')).toHaveTextContent('99+');
    });
  });
});

describe('the docs nav count', () => {
  const SEEN = `nullradix-docs-seen-${BOARD_ID}`;

  afterEach(() => {
    vi.useRealTimers();
  });

  function docsOf(...times: number[]) {
    return docsServer({
      items: times.map((modifiedAt, index) =>
        doc(`docs/adr/${String(index).padStart(4, '0')}-x.md`, { modifiedAt }),
      ),
    });
  }

  const docsLink = () => screen.findByRole('link', { name: 'Docs' });

  it('counts the documents newer than the time the docs page saved', async () => {
    docsOf(1000, 2000, 3000);
    window.localStorage.setItem(SEEN, '1500');
    renderApp('/dashboard');
    const link = await docsLink();
    await waitFor(() => {
      expect(link.querySelector('.nav-count')).toHaveTextContent('2');
    });
    expect(link).toHaveAccessibleDescription('2 waiting');
  });

  it('shows no count before the docs page was ever opened', async () => {
    const api = docsOf(1000, 2000);
    renderApp('/dashboard');
    const link = await docsLink();
    await waitFor(() => {
      expect(api.requests(`GET ${LIST}`)).not.toHaveLength(0);
    });
    expect(link.querySelector('.nav-count')).toBeNull();
  });

  it('caps a long count at 99+', async () => {
    docsOf(...Array.from({ length: 120 }, (_, index) => 2000 + index));
    window.localStorage.setItem(SEEN, '1000');
    renderApp('/dashboard');
    const link = await docsLink();
    await waitFor(() => {
      expect(link.querySelector('.nav-count')).toHaveTextContent('99+');
    });
  });

  it('falls to nothing once the docs page has shown the list', async () => {
    docsOf(1000, 2000);
    window.localStorage.setItem(SEEN, '1500');
    const { router } = renderApp('/dashboard');
    const link = await docsLink();
    await waitFor(() => {
      expect(link.querySelector('.nav-count')).toHaveTextContent('1');
    });
    await act(async () => {
      await router.navigate('/docs');
    });
    await screen.findByRole('tree', { name: 'Documents' });
    await waitFor(() => {
      expect(link.querySelector('.nav-count')).toBeNull();
    });
    expect(window.localStorage.getItem(SEEN)).toBe('2000');
  });

  it('reads the list again when the window gets the focus, not on a timer', async () => {
    const api = docsOf(1000);
    // vi.waitFor polls with the real timers, which stay
    vi.useFakeTimers({ toFake: ['setInterval', 'clearInterval'] });
    const { queryClient } = renderApp('/dashboard');
    await docsLink();
    await vi.waitFor(() => {
      expect(api.requests(`GET ${LIST}`)).toHaveLength(1);
    });
    await act(async () => {
      await vi.advanceTimersByTimeAsync(5 * 60_000);
    });
    expect(api.requests(`GET ${LIST}`)).toHaveLength(1);

    // the list is old enough to be read again
    await queryClient.invalidateQueries({ queryKey: docKeys.all, refetchType: 'none' });
    act(() => {
      focusManager.setFocused(false);
      focusManager.setFocused(true);
    });
    await vi.waitFor(() => {
      expect(api.requests(`GET ${LIST}`)).toHaveLength(2);
    });
    focusManager.setFocused(undefined);
  });

  it('does not read a list again that was read a few seconds ago', async () => {
    const api = docsOf(1000);
    vi.useFakeTimers({ toFake: ['setInterval', 'clearInterval', 'Date'] });
    const { queryClient } = renderApp('/dashboard');
    await docsLink();
    await vi.waitFor(() => {
      expect(api.requests(`GET ${LIST}`)).toHaveLength(1);
    });
    await vi.waitFor(() => {
      expect(queryClient.isFetching()).toBe(0);
    });
    // the client reads again a few microtasks after the focus, so they are let through
    const comeBack = async () => {
      await act(async () => {
        focusManager.setFocused(false);
        focusManager.setFocused(true);
        await vi.advanceTimersByTimeAsync(0);
      });
    };
    vi.setSystemTime(Date.now() + 10_000);
    await comeBack();
    expect(queryClient.isFetching()).toBe(0);
    expect(api.requests(`GET ${LIST}`)).toHaveLength(1);

    vi.setSystemTime(Date.now() + 30_000);
    await comeBack();
    await vi.waitFor(() => {
      expect(api.requests(`GET ${LIST}`)).toHaveLength(2);
    });
    focusManager.setFocused(undefined);
  });
});
