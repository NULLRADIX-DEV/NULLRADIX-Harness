import type { ShellProps } from '@nullradix/theme-sdk';
import { act, screen, waitFor, within } from '@testing-library/react';
import { describe, expect, it } from 'vitest';
import { usageQuery } from '../../features/accounts/queries';
import {
  INTERFACE_CACHE_KEY,
  INTERFACE_DEFAULTS,
  interfaceKeys,
  type InterfaceSettings,
} from '../../shared/lib/interfaceSettings';
import { fakeApi, interfaceServer, json, type Handler } from '../../test/fakeApi';
import { mockMatchMedia } from '../../test/matchMedia';
import { renderApp } from '../../test/renderApp';
import { renderShell } from '../../test/renderShell';
import { SIDEBAR_STORAGE_KEY, NARROW_QUERY } from './sidebar';

const USAGE = 'GET /api/v1/accounts/usage';
const ACCOUNTS = 'GET /api/v1/accounts';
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

// The accounts the page lists, with the names and limits the rings draw from.
function listing(...accounts: object[]): Handler {
  return () => json(200, { items: accounts, accountsDir: '/data/accounts' });
}

function account(slug: string, overrides: object = {}) {
  return {
    id: status(slug, NUMBERS).accountId,
    slug,
    name: slug,
    configDir: `/accounts/${slug}`,
    enabled: true,
    fallback: false,
    limitFiveHour: null,
    limitWeek: null,
    kind: 'claude',
    hasRunToken: false,
    createdAt: 1,
    updatedAt: 1,
    version: 1,
    ...overrides,
  };
}

function renderSidebar(
  seed: Partial<InterfaceSettings>,
  usage: Handler | undefined,
  accounts?: Handler,
) {
  const settings = { ...INTERFACE_DEFAULTS, ...seed, saved: true };
  window.localStorage.setItem(INTERFACE_CACHE_KEY, JSON.stringify(settings));
  const api = fakeApi({
    ...interfaceServer(settings).routes,
    ...(usage && { [USAGE]: usage }),
    ...(accounts && { [ACCOUNTS]: accounts }),
  });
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

  it('turns an arc orange from the limit of its account, marks the limit and names the ring from the account', async () => {
    renderSidebar(
      { claudeUsage: true },
      items(
        status('max', { ...NUMBERS, fiveHour: { percent: 60, resetsAt: null } }),
        status('pro', NUMBERS),
      ),
      listing(
        account('max', { name: 'Private Max', limitFiveHour: 50 }),
        account('pro', { limitFiveHour: 50, limitWeek: 5 }),
      ),
    );
    const dock = await screen.findByRole('region', { name: 'Claude usage' });
    const over = await within(dock).findByRole('link', { name: /^max: .*over its limit of 50 %/ });
    // 60 of a limit of 50 is over, the week has no limit and is not
    expect(over.querySelector('.usage-ring-arc.outer')).toHaveClass('over');
    expect(over.querySelector('.usage-ring-arc.inner')).not.toHaveClass('over');
    expect(over.querySelectorAll('.usage-ring-limit')).toHaveLength(1);
    expect(over.querySelector('.usage-ring-initials')).toHaveTextContent('PM');
    // 42 of 50 is calm, 7 of 5 is over
    const pro = within(dock).getByRole('link', { name: /^pro: / });
    expect(pro.querySelector('.usage-ring-arc.outer')).not.toHaveClass('over');
    expect(pro.querySelector('.usage-ring-arc.inner')).toHaveClass('over');
    expect(pro.querySelectorAll('.usage-ring-limit')).toHaveLength(2);
    expect(pro).toHaveAccessibleName(/week 7 %, over its limit of 5 %/);
  });

  it('draws the rings from the slug while the accounts are not there', async () => {
    renderSidebar({ claudeUsage: true }, items(status('max', NUMBERS)));
    const dock = await screen.findByRole('region', { name: 'Claude usage' });
    expect(dock.querySelector('.usage-ring-initials')).toHaveTextContent('MA');
    expect(dock.querySelector('.usage-ring-limit')).toBeNull();
    expect(dock.querySelector('.usage-ring-arc.over')).toBeNull();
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

  it('keeps a Codex account without limits yet as an empty ring', async () => {
    renderSidebar({ claudeUsage: true }, items(status('gpt', nothing('no-data'))));
    const dock = await screen.findByRole('region', { name: 'Claude usage' });
    const ring = within(dock).getByRole('link', { name: 'gpt: usage unavailable' });
    expect(ring.querySelector('.usage-ring')).toHaveClass('empty');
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

  it('shows on a narrow window, where the sidebar is a bar without a collapse button', async () => {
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

describe('the usage switch while the sidebar is open', () => {
  function setting(change: Partial<InterfaceSettings>) {
    return { ...INTERFACE_DEFAULTS, ...change, saved: true };
  }

  it('reads the usage anew when it is switched on, and stops asking when it is switched off', async () => {
    const { api, queryClient } = renderSidebar(
      { claudeUsage: false },
      items(status('max', NUMBERS)),
    );
    await waitFor(() => {
      expect(queryClient.getQueryState(interfaceKeys.all)?.status).toBe('success');
    });
    // the daemon said "off" a moment ago: that reading is fresh and says nothing is there
    queryClient.setQueryData(usageQuery().queryKey, { enabled: false, items: [] });
    expect(screen.queryByRole('region', { name: 'Claude usage' })).not.toBeInTheDocument();

    act(() => {
      queryClient.setQueryData(interfaceKeys.all, setting({ claudeUsage: true }));
    });
    expect(await screen.findByRole('region', { name: 'Claude usage' })).toBeInTheDocument();
    expect(api.requests(USAGE)).toHaveLength(1);

    act(() => {
      queryClient.setQueryData(interfaceKeys.all, setting({ claudeUsage: false }));
    });
    await waitFor(() => {
      expect(screen.queryByRole('region', { name: 'Claude usage' })).not.toBeInTheDocument();
    });
    await queryClient.invalidateQueries({ queryKey: usageQuery().queryKey });
    expect(api.requests(USAGE)).toHaveLength(1);
  });
});
