import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { act, render, screen } from '@testing-library/react';
import { MemoryRouter, useLocation } from 'react-router';
import { afterEach, beforeEach, describe, expect, it, vi, type MockInstance } from 'vitest';
import { FakeEventSource } from '../../test/eventSource';
import { ChangeStream } from '../../shared/live/ChangeStream';
import { BrowserNotices } from './BrowserNotices';

class FakeNotification {
  static permission: NotificationPermission = 'granted';
  static instances: FakeNotification[] = [];
  onclick: (() => void) | null = null;
  closed = false;
  readonly title: string;
  readonly options: NotificationOptions | undefined;

  constructor(title: string, options?: NotificationOptions) {
    this.title = title;
    this.options = options;
    FakeNotification.instances.push(this);
  }

  close(): void {
    this.closed = true;
  }
}

const NOTICE = {
  kind: 'review',
  tag: 't-ARC-0042',
  title: 'Ready for review',
  body: 'ARC-0042 Favorites\nPlease look',
  path: '/open/ticket/ARC-0042',
  urgent: true,
};

function Where() {
  return <p data-testid="where">{useLocation().pathname}</p>;
}

function renderNotices() {
  render(
    <QueryClientProvider client={new QueryClient()}>
      <MemoryRouter initialEntries={['/board']}>
        <ChangeStream enabled registry={{}}>
          <BrowserNotices />
          <Where />
        </ChangeStream>
      </MemoryRouter>
    </QueryClientProvider>,
  );
}

function arrives(notice: unknown = NOTICE) {
  act(() => {
    FakeEventSource.latest().emit('notice', notice);
  });
}

function tabIs(state: { hidden: boolean; focused: boolean }) {
  vi.spyOn(document, 'hidden', 'get').mockReturnValue(state.hidden);
  vi.spyOn(document, 'hasFocus').mockReturnValue(state.focused);
}

function clicked(): void {
  const shown = FakeNotification.instances[0];
  if (!shown?.onclick) throw new Error('no notification to click');
  act(() => {
    shown.onclick?.();
  });
}

describe('BrowserNotices', () => {
  let focus: MockInstance<() => void>;

  beforeEach(() => {
    focus = vi.spyOn(window, 'focus').mockReturnValue(undefined);
    FakeNotification.permission = 'granted';
    FakeNotification.instances = [];
    vi.stubGlobal('Notification', FakeNotification);
    tabIs({ hidden: true, focused: false });
  });

  afterEach(() => {
    vi.restoreAllMocks();
    Reflect.deleteProperty(window, '__TAURI_INTERNALS__');
  });

  it('shows a notice at the caps made of emoji and one for a path with umlauts', () => {
    renderNotices();
    const title = '\u{1F600}'.repeat(100);
    const body = '\u{1F600}'.repeat(200);
    arrives({ ...NOTICE, title, body, path: '/docs/\u00dcbersicht.md' });
    expect(FakeNotification.instances[0]?.title).toBe(title);
    clicked();
    expect(screen.getByTestId('where')).toHaveTextContent('/docs/\u00dcbersicht.md');
  });

  it('shows a notice of the stream with title, body and tag while the tab is hidden', () => {
    renderNotices();
    arrives();
    expect(FakeNotification.instances).toHaveLength(1);
    const shown = FakeNotification.instances[0];
    expect(shown?.title).toBe('Ready for review');
    expect(shown?.options).toEqual({ body: 'ARC-0042 Favorites\nPlease look', tag: 't-ARC-0042' });
  });

  it('shows it when the tab is visible but not focused', () => {
    tabIs({ hidden: false, focused: false });
    renderNotices();
    arrives();
    expect(FakeNotification.instances).toHaveLength(1);
  });

  it('shows nothing while the tab is visible and focused', () => {
    tabIs({ hidden: false, focused: true });
    renderNotices();
    arrives();
    expect(FakeNotification.instances).toHaveLength(0);
  });

  it('shows nothing without the permission', () => {
    renderNotices();
    for (const permission of ['default', 'denied'] as const) {
      FakeNotification.permission = permission;
      arrives();
    }
    expect(FakeNotification.instances).toHaveLength(0);
  });

  it('shows nothing in a browser without notifications', () => {
    vi.stubGlobal('Notification', undefined);
    renderNotices();
    expect(() => {
      arrives();
    }).not.toThrow();
  });

  it('shows nothing inside the desktop shell, which has its own delivery', () => {
    Reflect.set(window, '__TAURI_INTERNALS__', { invoke: () => Promise.resolve(null) });
    renderNotices();
    arrives();
    expect(FakeNotification.instances).toHaveLength(0);
  });

  it('ignores a notice the page cannot read', () => {
    renderNotices();
    arrives({ ...NOTICE, body: undefined });
    arrives({ ...NOTICE, urgent: 'yes' });
    arrives({ ...NOTICE, title: 'x'.repeat(101) });
    expect(FakeNotification.instances).toHaveLength(0);
  });

  it('focuses the window, opens the path with the router and closes the notice on a click', () => {
    renderNotices();
    arrives();
    clicked();
    expect(screen.getByTestId('where')).toHaveTextContent('/open/ticket/ARC-0042');
    expect(focus).toHaveBeenCalledOnce();
    expect(FakeNotification.instances[0]?.closed).toBe(true);
  });

  it.each(['https://evil.example/x', '//evil.example/x', '/\\evil.example', 'board', '', '/a\nb'])(
    'does not open the path %j on a click',
    (path) => {
      renderNotices();
      arrives({ ...NOTICE, path });
      clicked();
      expect(screen.getByTestId('where')).toHaveTextContent('/board');
      expect(FakeNotification.instances[0]?.closed).toBe(true);
    },
  );

  it('does not show a notice twice when the stream reconnects', () => {
    renderNotices();
    arrives();
    act(() => {
      FakeEventSource.latest().fail();
    });
    expect(FakeNotification.instances).toHaveLength(1);
  });
});
