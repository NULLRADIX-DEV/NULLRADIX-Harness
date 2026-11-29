import { render, screen, waitFor, within } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { MemoryRouter } from 'react-router';
import { describe, expect, it, vi } from 'vitest';
import { AppProviders } from '../../app/providers';
import { createQueryClient } from '../../app/queryClient';
import type { components } from '../../shared/api/client';
import { statusDto } from '../../test/dispatcherFixture';
import { fakeApi, json, problem } from '../../test/fakeApi';
import { DispatcherOverview } from './DispatcherOverview';
import { describeOp } from './SuggestionsSection';

type SuggestionList = components['schemas']['SuggestionListDto'];
type Suggestion = components['schemas']['SuggestionDto'];

const AT = Date.UTC(2026, 10, 29, 9, 30);

// The query of the nth request to a route.
function queryOf(requests: Request[], index: number): URLSearchParams {
  const request = requests.at(index);
  if (!request) throw new Error(`no request ${String(index)}`);
  return new URL(request.url).searchParams;
}

function suggestion(overrides: Partial<Suggestion> = {}): Suggestion {
  return {
    id: '0123456789abcdef',
    kind: 'turns-too-low',
    title: 'Turn limit too tight: small',
    reason: '3 of 10 runs stopped.',
    profile: 'small',
    rule: null,
    patch: [{ path: 'profiles.small.maxTurns', from: 40, to: 60 }],
    weight: 0.9,
    evidence: { runs: 10, hits: 3, rate: 0.3 },
    ...overrides,
  };
}

function list(overrides: Partial<SuggestionList> = {}): SuggestionList {
  return {
    configHash: 'hash-1',
    runs: 10,
    projects: 1,
    windowStartsAt: AT,
    items: [],
    dismissed: [],
    insufficient: [],
    ...overrides,
  };
}

const busyStatus = statusDto({
  state: 'running',
  active: 1,
  runs: [
    {
      id: 'run-1',
      kind: 'work',
      subject: 'ARC-0001',
      profile: 'small',
      model: 'sonnet',
      effort: 'high',
      startedAt: AT,
      account: 'max',
      unlocks: 2,
    },
  ],
  tickets: [
    {
      key: 'ARC-0002',
      title: 'Style it',
      reason: 'waits for ARC-0001',
      waitsOn: ['ARC-0001'],
      ready: false,
    },
    {
      key: 'ARC-0003',
      title: 'Ship it',
      reason: 'ready - waits for a free place',
      waitsOn: [],
      ready: true,
    },
    {
      key: 'ARC-0004',
      title: 'Polish it',
      reason: 'waits for ARC-0002',
      waitsOn: ['ARC-0002'],
      ready: false,
    },
  ],
  steps: [
    { number: 1, next: true, keys: ['ARC-0002', 'ARC-0003'] },
    { number: 2, next: false, keys: ['ARC-0004'] },
  ],
  merges: [
    {
      ticket: 'ARC-0009',
      phase: 'pending',
      branch: 'worker/arc-0009',
      target: 'main',
      note: null,
      queuedAt: AT,
    },
    {
      ticket: 'ARC-0010',
      phase: 'conflict-session',
      branch: 'worker/arc-0010',
      target: null,
      note: null,
      queuedAt: AT,
    },
  ],
  accountPauses: [{ accountId: 'acc-1', account: 'pro', pausedUntil: AT, reason: 'usage-limit' }],
});

function renderOverview(handlers: Parameters<typeof fakeApi>[0] = {}) {
  const api = fakeApi({
    'GET /api/v1/dispatcher': () => json(200, busyStatus),
    'GET /api/v1/dispatcher/suggestions': () => json(200, list()),
    ...handlers,
  });
  const onClose = vi.fn();
  render(
    <AppProviders queryClient={createQueryClient({ retry: false })}>
      <MemoryRouter>
        <DispatcherOverview onClose={onClose} />
      </MemoryRouter>
    </AppProviders>,
  );
  return { api, onClose };
}

describe('DispatcherOverview', () => {
  it('shows workers, the merge queue, account pauses and the planned steps', async () => {
    renderOverview();
    const workers = await screen.findByRole('list', { name: 'Running workers' });
    expect(within(workers).getByRole('link', { name: 'ARC-0001' })).toHaveAttribute(
      'href',
      '/board?ticket=ARC-0001',
    );
    expect(within(workers).getByText('frees 2')).toBeInTheDocument();
    expect(within(workers).getByText(/small - sonnet\/high - max/)).toBeInTheDocument();
    expect(within(workers).getByText('Conflict session')).toBeInTheDocument();
    const queue = screen.getByRole('region', { name: 'Merge queue' });
    expect(within(queue).getByText('worker/arc-0009 -> main')).toBeInTheDocument();
    expect(within(queue).queryByText(/arc-0010/)).not.toBeInTheDocument();
    expect(screen.getByText(/pro paused until/)).toBeInTheDocument();
    const planned = screen.getByRole('complementary', { name: 'Planned' });
    expect(within(planned).getByText('3 tickets in 2 steps')).toBeInTheDocument();
    const first = within(planned).getByRole('button', { name: /Step 01/ });
    expect(first).toHaveAttribute('aria-expanded', 'true');
    expect(within(first).getByText('next')).toBeInTheDocument();
    expect(within(planned).getByText('ready - waits for a free place')).toHaveClass('ready');
    const second = within(planned).getByRole('button', { name: /Step 02/ });
    expect(second).toHaveAttribute('aria-expanded', 'false');
    expect(within(second).getByText('Polish it')).toBeInTheDocument();
    await userEvent.click(second);
    expect(second).toHaveAttribute('aria-expanded', 'true');
    expect(within(planned).getByRole('link', { name: 'ARC-0004' })).toBeInTheDocument();
  });

  it('runs a pass and closes on Escape', async () => {
    const { api, onClose } = renderOverview({
      'POST /api/v1/dispatcher/passes': () =>
        json(200, { at: AT, started: [], merged: [], queued: [], released: [], errors: [] }),
    });
    await userEvent.click(await screen.findByRole('button', { name: 'Run pass now' }));
    await waitFor(() => {
      expect(api.requests('POST /api/v1/dispatcher/passes')).toHaveLength(1);
    });
    await userEvent.keyboard('{Escape}');
    expect(onClose).toHaveBeenCalled();
  });

  it('opens the log of a run and pages to older lines', async () => {
    const line = (id: string, message: string) => ({
      id,
      at: AT,
      level: 'info',
      message,
      runId: 'run-1',
      subject: 'ARC-0001',
    });
    const { api } = renderOverview({
      'GET /api/v1/dispatcher/log': (request) => {
        const before = new URL(request.url).searchParams.get('before');
        return before === null
          ? json(200, { items: [line('l-2', 'started ARC-0001')], next: 'cursor-1' })
          : json(200, { items: [line('l-1', 'claimed ARC-0001')], next: null });
      },
    });
    await userEvent.click(await screen.findByRole('button', { name: 'Log of ARC-0001' }));
    const dialog = await screen.findByRole('dialog', { name: 'Log of the run' });
    expect(await within(dialog).findByText('started ARC-0001')).toBeInTheDocument();
    const query = queryOf(api.requests('GET /api/v1/dispatcher/log'), 0);
    expect(query.get('runId')).toBe('run-1');
    expect(query.get('level')).toBe('info');
    await userEvent.click(within(dialog).getByRole('button', { name: 'Older lines' }));
    expect(await within(dialog).findByText('claimed ARC-0001')).toBeInTheDocument();
    expect(queryOf(api.requests('GET /api/v1/dispatcher/log'), 1).get('before')).toBe('cursor-1');
    expect(within(dialog).queryByRole('button', { name: 'Older lines' })).not.toBeInTheDocument();
    expect(within(dialog).getByRole('list', { name: 'Log lines' })).toHaveFocus();
    await userEvent.keyboard('{Escape}');
    expect(screen.queryByRole('dialog', { name: 'Log of the run' })).not.toBeInTheDocument();
    expect(screen.getByRole('dialog', { name: 'Dispatcher' })).toBeInTheDocument();
  });

  it('filters the log by level and subject', async () => {
    const { api } = renderOverview({
      'GET /api/v1/dispatcher/log': () => json(200, { items: [], next: null }),
    });
    await userEvent.click(await screen.findByRole('button', { name: 'Show the log' }));
    const dialog = await screen.findByRole('dialog', { name: 'Dispatcher log' });
    expect(await within(dialog).findByText('No lines.')).toBeInTheDocument();
    await userEvent.selectOptions(within(dialog).getByLabelText('Level'), 'error');
    await userEvent.type(within(dialog).getByLabelText('Ticket or question'), 'ARC-0007');
    await userEvent.click(within(dialog).getByRole('button', { name: 'Filter' }));
    await waitFor(() => {
      const query = queryOf(api.requests('GET /api/v1/dispatcher/log'), -1);
      expect([query.get('level'), query.get('subject'), query.get('runId')]).toEqual([
        'error',
        'ARC-0007',
        null,
      ]);
    });
  });

  it('applies a suggestion with the hash of its list and shows what changed', async () => {
    const after = list({ configHash: 'hash-2' });
    const { api } = renderOverview({
      'GET /api/v1/dispatcher/suggestions': () =>
        json(
          200,
          list({
            items: [
              suggestion(),
              suggestion({
                id: 'aaaaaaaaaaaaaaaa',
                kind: 'context-full',
                title: 'Context runs full: small',
                patch: null,
              }),
            ],
          }),
        ),
      'POST /api/v1/dispatcher/suggestions/0123456789abcdef/apply': () =>
        json(200, {
          config: { config: {}, hash: 'hash-2', version: 2, updatedAt: AT },
          list: after,
        }),
    });
    const changes = await screen.findByRole('region', { name: 'Changes' });
    expect(within(changes).getByText('small: turns 40 -> 60')).toBeInTheDocument();
    const hints = screen.getByRole('region', { name: 'Hints' });
    expect(within(hints).queryByRole('button', { name: 'Apply' })).not.toBeInTheDocument();
    await userEvent.click(within(changes).getByRole('button', { name: 'Apply' }));
    expect(await screen.findByText('Applied: small: turns 40 -> 60')).toBeInTheDocument();
    const [sent] = api.requests('POST /api/v1/dispatcher/suggestions/0123456789abcdef/apply');
    expect(await sent?.json()).toEqual({ configHash: 'hash-1' });
    expect(
      screen.getByText('Nothing stands out; the dispatcher runs smoothly.'),
    ).toBeInTheDocument();
  });

  it('reloads the list when the configuration changed meanwhile', async () => {
    let calls = 0;
    renderOverview({
      'GET /api/v1/dispatcher/suggestions': () => {
        calls += 1;
        return json(200, list({ items: calls === 1 ? [suggestion()] : [] }));
      },
      'POST /api/v1/dispatcher/suggestions/0123456789abcdef/apply': () =>
        problem(409, 'suggestion-config-changed', 'reload'),
    });
    await userEvent.click(await screen.findByRole('button', { name: 'Apply' }));
    expect(
      await screen.findByText(
        'The configuration changed meanwhile; the suggestions were worked out again.',
      ),
    ).toBeInTheDocument();
    await waitFor(() => {
      expect(calls).toBeGreaterThan(1);
    });
  });

  it('hides a suggestion and shows it again', async () => {
    const hidden = list({
      dismissed: [suggestion()],
      insufficient: [{ profile: 'large', runs: 2, needed: 5 }],
    });
    const { api } = renderOverview({
      'GET /api/v1/dispatcher/suggestions': () => json(200, list({ items: [suggestion()] })),
      'POST /api/v1/dispatcher/suggestions/0123456789abcdef/dismiss': () => json(200, hidden),
      'DELETE /api/v1/dispatcher/suggestions/0123456789abcdef/dismiss': () =>
        json(200, list({ items: [suggestion()] })),
    });
    await userEvent.click(await screen.findByRole('button', { name: 'Hide' }));
    const toggle = await screen.findByRole('button', { name: '1 hidden - show them' });
    expect(screen.getByText('Too few runs: large (2/5)')).toBeInTheDocument();
    await userEvent.click(toggle);
    await userEvent.click(screen.getByRole('button', { name: 'Show again' }));
    await waitFor(() => {
      expect(
        api.requests('DELETE /api/v1/dispatcher/suggestions/0123456789abcdef/dismiss'),
      ).toHaveLength(1);
    });
    expect(await screen.findByRole('button', { name: 'Apply' })).toBeInTheDocument();
  });
});

describe('describeOp', () => {
  it('names profile fields, rules and the default profile', () => {
    expect(describeOp({ path: 'profiles.small.timeoutMinutes', from: 30, to: 45 })).toBe(
      'small: time limit (min) 30 -> 45',
    );
    expect(describeOp({ path: 'rules.0.profile', from: 'small', to: 'medium' })).toBe(
      'rule 1: profile small -> medium',
    );
    expect(describeOp({ path: 'defaultProfile', from: 'small', to: 'medium' })).toBe(
      'default profile small -> medium',
    );
  });
});
