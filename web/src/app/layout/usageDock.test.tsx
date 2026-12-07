import type { ShellProps } from '@nullradix/theme-sdk';
import { screen, waitFor, within } from '@testing-library/react';
import { describe, expect, it } from 'vitest';
import { usageQuery } from '../../features/accounts/queries';
import {
  INTERFACE_CACHE_KEY,
  INTERFACE_DEFAULTS,
  type InterfaceSettings,
} from '../../shared/lib/interfaceSettings';
import { fakeApi, interfaceServer, json, type Handler } from '../../test/fakeApi';
import { mockMatchMedia } from '../../test/matchMedia';
import { renderApp } from '../../test/renderApp';
import { renderShell } from '../../test/renderShell';
import { SIDEBAR_STORAGE_KEY, NARROW_QUERY } from './sidebar';
import { initials } from './UsageDock';

const USAGE = 'GET /api/v1/accounts/usage';
const SETTINGS = 'GET /api/v1/settings/interface';

function status(slug: string, usage: object) {
  return {
    accountId: `0190a0b0-0000-7000-8000-0000000000${slug === 'max' ? 'a1' : 'a2'}`,
    slug,
    loggedIn: true,
    folder: `/accounts/${slug}`,
    usage,
  };
}

const NUMBERS = {
  available: true,
  reason: null,
  plan: 'max',
  fiveHour: { percent: 42, resetsAt: null },
  sevenDay: { percent: 7, resetsAt: null },
  fetchedAt: 1,
};

function nothing(reason: string) {
  return {
    available: false,
    reason,
    plan: null,
    fiveHour: null,
    sevenDay: null,
    fetchedAt: null,
  };
}

function renderSidebar(seed: Partial<InterfaceSettings>, usage: Handler | undefined) {
  const settings = { ...INTERFACE_DEFAULTS, ...seed, saved: true };
  window.localStorage.setItem(INTERFACE_CACHE_KEY, JSON.stringify(settings));
  const api = fakeApi({ ...interfaceServer(settings).routes, ...(usage && { [USAGE]: usage }) });
  const view = renderApp('/board');
  return { api, ...view };
}

function items(...list: object[]): Handler {
  return () => json(200, { enabled: true, items: list });
}

describe('the usage dock', () => {
  it('shows the rings of the accounts in the foot of the sidebar when the usage is on', async () => {
    renderSidebar({ claudeUsage: true }, items(status('max', NUMBERS)));
    const dock = await screen.findByRole('region', { name: 'Claude usage' });
    expect(dock.closest('footer')).toHaveClass('shell-foot');
    const ring = within(dock).getByRole('link', {
      name: 'max: 5 hour window 42 %; week 7 %',
    });
    expect(ring).toHaveAttribute('href', '/settings#accounts');
    expect(dock.querySelectorAll('.usage-ring-arc.outer')).toHaveLength(1);
    expect(dock.querySelectorAll('.usage-ring-arc.inner')).toHaveLength(1);
    expect(dock.querySelector('.usage-ring-initials')).toHaveTextContent('MA');
  });

  it('shows nothing and asks for nothing while the usage is off', async () => {
    const { api } = renderSidebar({ claudeUsage: false }, items(status('max', NUMBERS)));
    await waitFor(() => {
      expect(api.requests(SETTINGS).length).toBeGreaterThan(0);
    });
    expect(screen.queryByRole('region', { name: 'Claude usage' })).not.toBeInTheDocument();
    expect(api.requests(USAGE)).toHaveLength(0);
  });

  it('shows nothing when the daemon says the usage is off', async () => {
    const { api, queryClient } = renderSidebar({ claudeUsage: true }, () =>
      json(200, { enabled: false, items: [status('max', nothing('off'))] }),
    );
    await waitFor(() => {
      expect(queryClient.getQueryState(usageQuery().queryKey)?.status).toBe('success');
    });
    expect(api.requests(USAGE).length).toBeGreaterThan(0);
    expect(screen.queryByRole('region', { name: 'Claude usage' })).not.toBeInTheDocument();
  });

  it('turns a ring critical from 85 percent', async () => {
    renderSidebar(
      { claudeUsage: true },
      items(
        status('max', { ...NUMBERS, fiveHour: { percent: 85, resetsAt: null } }),
        status('pro', NUMBERS),
      ),
    );
    const dock = await screen.findByRole('region', { name: 'Claude usage' });
    expect(dock.querySelectorAll('.usage-ring-arc.crit')).toHaveLength(1);
    const critical = within(dock).getByRole('link', { name: /^max: / });
    expect(critical.querySelector('.usage-ring-arc.outer')).toHaveClass('crit');
    const calm = within(dock).getByRole('link', { name: /^pro: / });
    expect(calm.querySelector('.crit')).toBeNull();
  });

  it('keeps an account whose limits fail for now as an empty ring and drops one without a login', async () => {
    renderSidebar(
      { claudeUsage: true },
      items(status('max', nothing('request-failed')), status('pro', nothing('no-login'))),
    );
    const dock = await screen.findByRole('region', { name: 'Claude usage' });
    const ring = within(dock).getByRole('link', { name: 'max: usage unavailable' });
    expect(ring.querySelector('.usage-ring')).toHaveClass('empty');
    expect(within(dock).getAllByRole('link')).toHaveLength(1);
  });

  it('shows no dock when no account has anything to show', async () => {
    const { queryClient } = renderSidebar(
      { claudeUsage: true },
      items(status('max', nothing('no-login'))),
    );
    await waitFor(() => {
      expect(queryClient.getQueryState(usageQuery().queryKey)?.status).toBe('success');
    });
    expect(screen.queryByRole('region', { name: 'Claude usage' })).not.toBeInTheDocument();
  });

  it('shows in the collapsed sidebar and on a narrow window without the collapse button', async () => {
    window.localStorage.setItem(SIDEBAR_STORAGE_KEY, 'collapsed');
    mockMatchMedia((query) => query === NARROW_QUERY);
    renderSidebar({ claudeUsage: true }, items(status('max', NUMBERS)));
    const dock = await screen.findByRole('region', { name: 'Claude usage' });
    expect(dock).toBeInTheDocument();
    expect(screen.queryByRole('button', { name: /sidebar/ })).not.toBeInTheDocument();
  });

  it('shows in the collapsed sidebar next to the collapse button', async () => {
    window.localStorage.setItem(SIDEBAR_STORAGE_KEY, 'collapsed');
    renderSidebar({ claudeUsage: true }, items(status('max', NUMBERS)));
    const dock = await screen.findByRole('region', { name: 'Claude usage' });
    const foot = dock.closest('footer');
    if (!foot) throw new Error('no foot');
    expect(within(foot).getByRole('button', { name: 'Expand sidebar' })).toBeVisible();
  });
});

describe('a theme shell', () => {
  it('keeps its own usage part and gets no dock and no pill', async () => {
    const settings = { ...INTERFACE_DEFAULTS, claudeUsage: true, saved: true };
    window.localStorage.setItem(INTERFACE_CACHE_KEY, JSON.stringify(settings));
    window.localStorage.setItem(SIDEBAR_STORAGE_KEY, 'collapsed');
    const Shell = ({ nav, content, parts }: ShellProps) => (
      <div data-testid="theme-shell">
        {parts.usage}
        <nav aria-label="Theme navigation">{nav}</nav>
        {content}
      </div>
    );
    renderShell({ id: 'ocean', slots: { Shell } }, { routes: interfaceServer(settings).routes });
    expect(await screen.findByTestId('theme-shell')).toBeInTheDocument();
    expect(await screen.findByText('42% of 5 h')).toBeVisible();
    expect(screen.queryByRole('region', { name: 'Claude usage' })).not.toBeInTheDocument();
    expect(document.querySelector('.rail-pill')).toBeNull();
  });
});

describe('initials', () => {
  it('takes the first letters of two words or the first two of one', () => {
    expect(initials('Private Max')).toBe('PM');
    expect(initials('support')).toBe('SU');
    expect(initials('ada@example.com')).toBe('AD');
    expect(initials('')).toBe('');
  });
});
