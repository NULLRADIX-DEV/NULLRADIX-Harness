import { render, screen, waitFor, within } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { MemoryRouter } from 'react-router';
import { describe, expect, it, vi } from 'vitest';
import { AppProviders } from '../../app/providers';
import { createQueryClient } from '../../app/queryClient';
import type { components } from '../../shared/api/client';
import { choose } from '../../test/select';
import { overviewDto } from '../../test/dispatcherFixture';
import { fakeApi, json, problem } from '../../test/fakeApi';
import { knownValueRoutes, optionNames } from '../../test/knownValues';
import {
  assistantEvent,
  dispatchRun,
  logEvent,
  logPage,
  runDetail,
  textBlock,
} from '../../test/runFixtures';
import { DispatcherOverview } from './DispatcherOverview';
import { LateFailureProvider } from './lateFailure';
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

const busyRun = {
  id: 'run-1',
  kind: 'work',
  subject: 'ARC-0001',
  profile: 'small',
  model: 'sonnet',
  effort: 'high',
  startedAt: AT,
} as const;

const busyTickets = [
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
    note: 'Codex CLI 0.150.0 is older than 0.162.0; update it with `codex update`',
  },
  {
    key: 'ARC-0004',
    title: 'Polish it',
    reason: 'waits for ARC-0002',
    waitsOn: ['ARC-0002'],
    ready: false,
  },
];

const busyOverview = overviewDto(
  {
    workers: [{ run: busyRun, account: 'max', unlocks: 2, title: 'Build the login' }],
    steps: [
      { number: 1, next: true, keys: ['ARC-0002', 'ARC-0003'] },
      { number: 2, next: false, keys: ['ARC-0004'] },
    ],
    merges: [
      {
        id: 'job-9',
        ticket: 'ARC-0009',
        phase: 'pending',
        branch: 'worker/arc-0009',
        target: 'main',
        note: null,
        queuedAt: AT,
      },
      {
        id: 'job-10',
        ticket: 'ARC-0010',
        phase: 'conflict-session',
        branch: 'worker/arc-0010',
        target: null,
        note: null,
        queuedAt: AT,
      },
    ],
    accountPauses: [
      { accountId: 'acc-1', account: 'pro', pausedUntil: AT, reason: 'usage-limit' },
      { accountId: 'acc-2', account: 'team', pausedUntil: AT, reason: 'auth-missing' },
    ],
    research: { active: 1, wip: 2, auto: true, maxPerDay: 5, today: 3, retryUntil: AT },
  },
  {
    state: 'running',
    active: 1,
    runs: [busyRun],
    tickets: busyTickets,
    lastErrors: ['git failed', 'git failed'],
  },
);

function renderOverview(
  handlers: Parameters<typeof fakeApi>[0] = {},
  boardId: string | null = null,
) {
  const api = fakeApi({
    'GET /api/v1/dispatcher/overview': () => json(200, busyOverview),
    'GET /api/v1/dispatcher/suggestions': () => json(200, list()),
    ...handlers,
  });
  const onClose = vi.fn();
  render(
    <AppProviders queryClient={createQueryClient({ retry: false })}>
      <MemoryRouter>
        <LateFailureProvider>
          <DispatcherOverview boardId={boardId} onClose={onClose} />
        </LateFailureProvider>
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
    expect(within(workers).getByText('Build the login')).toBeInTheDocument();
    expect(within(workers).getByText(/small - sonnet\/high - max/)).toBeInTheDocument();
    expect(within(workers).getByText('Conflict session')).toBeInTheDocument();
    const queue = screen.getByRole('region', { name: 'Merge queue' });
    expect(within(queue).getByText('worker/arc-0009 -> main')).toBeInTheDocument();
    expect(within(queue).queryByText(/arc-0010/)).not.toBeInTheDocument();
    const pauses = screen.getByRole('list', { name: 'Paused accounts' });
    expect(within(pauses).getByText(/^pro: usage limit until/)).toBeInTheDocument();
    expect(within(pauses).getByText(/^team: login missing until/)).toBeInTheDocument();
    const stat = (text: string) =>
      screen.getByText((_, element) => element?.tagName === 'SPAN' && element.textContent === text);
    expect(stat('Research 1/2')).toBeInTheDocument();
    expect(stat('Automatic on')).toBeInTheDocument();
    expect(stat('Today 3/5')).toBeInTheDocument();
    expect(screen.getByText(/^Research automation paused until/)).toBeInTheDocument();
    const errors = screen.getByRole('region', { name: 'Errors of the last pass' });
    expect(within(errors).getAllByText('git failed')).toHaveLength(2);
    const planned = screen.getByRole('complementary', { name: 'Planned' });
    expect(within(planned).getByText('3 tickets in 2 steps')).toBeInTheDocument();
    const first = within(planned).getByRole('button', { name: /Step 01/ });
    expect(first).toHaveAttribute('aria-expanded', 'true');
    expect(within(first).getByText('next')).toBeInTheDocument();
    expect(within(planned).getByText('ready - waits for a free place')).toHaveClass('ready');
    expect(within(planned).getByText(/^Codex CLI 0.150.0 is older than 0.162.0/)).not.toHaveClass(
      'ready',
    );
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

  it('closes when a ticket is opened from it', async () => {
    const { onClose } = renderOverview();
    const planned = await screen.findByRole('complementary', { name: 'Planned' });
    await userEvent.click(within(planned).getByRole('link', { name: 'ARC-0002' }));
    expect(onClose).toHaveBeenCalledTimes(1);
    const queue = screen.getByRole('region', { name: 'Merge queue' });
    await userEvent.click(within(queue).getByRole('link', { name: 'ARC-0009' }));
    const workers = screen.getByRole('list', { name: 'Running workers' });
    await userEvent.click(within(workers).getByRole('link', { name: 'ARC-0001' }));
    await userEvent.click(within(workers).getByRole('link', { name: 'ARC-0010' }));
    expect(onClose).toHaveBeenCalledTimes(4);
  });

  it('lists the tickets whose checks run and leaves through their link', async () => {
    const { onClose } = renderOverview({
      'GET /api/v1/dispatcher/overview': () =>
        json(
          200,
          overviewDto({
            checks: [
              { ticket: 'ARC-0005', runId: 'run-5', startedAt: AT, steps: 2 },
              { ticket: 'ARC-0006', runId: 'run-6', startedAt: AT, steps: 1 },
            ],
          }),
        ),
    });
    const checks = await screen.findByRole('region', { name: 'Checks before review' });
    expect(within(checks).getByText('2 checks')).toBeInTheDocument();
    expect(within(checks).getByText('1 check')).toBeInTheDocument();
    expect(within(checks).getAllByText(/^since /)).toHaveLength(2);
    await userEvent.click(within(checks).getByRole('link', { name: 'ARC-0005' }));
    expect(onClose).toHaveBeenCalledTimes(1);
  });

  it('shows no checks while none run', async () => {
    renderOverview({ 'GET /api/v1/dispatcher/overview': () => json(200, overviewDto()) });
    await screen.findByText('No workers running.');
    expect(screen.queryByRole('region', { name: 'Checks before review' })).not.toBeInTheDocument();
  });

  it('asks for the readiness of the shown board and says when the dispatcher skips it', async () => {
    const { api } = renderOverview(
      {
        'GET /api/v1/dispatcher/overview': () =>
          json(200, overviewDto({ boardDispatches: false }, { boardId: 'board-1' })),
      },
      'board-1',
    );
    expect(
      await screen.findByText('The dispatcher does not take tickets of this board.'),
    ).toBeInTheDocument();
    expect(queryOf(api.requests('GET /api/v1/dispatcher/overview'), 0).get('boardId')).toBe(
      'board-1',
    );
  });

  it('shows the output of a running worker in its run view', async () => {
    renderOverview({
      'GET /api/v1/runs': (request) => {
        expect(new URL(request.url).searchParams.get('ticketKey')).toBe('ARC-0001');
        return json(200, {
          items: [
            dispatchRun({ id: 'run-0' }),
            dispatchRun({ id: 'run-1', label: 'work ARC-0001', status: 'running' }),
          ],
        });
      },
      'GET /api/v1/runs/run-1': () => json(200, runDetail({ id: 'run-1' })),
      'GET /api/v1/runs/run-1/log': () =>
        json(
          200,
          logPage([logEvent(1, assistantEvent([textBlock('Reading the login code')]))], false),
        ),
    });
    await userEvent.click(await screen.findByRole('button', { name: 'Output of ARC-0001' }));
    const dialog = await screen.findByRole('dialog', { name: 'Run of ARC-0001' });
    const run = await within(dialog).findByRole('region', { name: 'Run work ARC-0001' });
    expect(within(run).getByRole('button', { expanded: true })).toBeInTheDocument();
    expect(await within(run).findByText('Reading the login code')).toBeInTheDocument();
    await userEvent.click(within(dialog).getByRole('button', { name: 'Close' }));
    expect(screen.queryByRole('dialog', { name: 'Run of ARC-0001' })).not.toBeInTheDocument();
  });

  it('looks again once a pause ends by time', async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    try {
      const soon = Date.now() + 5000;
      const { api } = renderOverview({
        'GET /api/v1/dispatcher/overview': () =>
          json(
            200,
            overviewDto({
              accountPauses: [
                { accountId: 'acc-1', account: 'pro', pausedUntil: soon, reason: 'manual' },
              ],
            }),
          ),
      });
      expect(await screen.findByText(/^pro: paused by hand until/)).toBeInTheDocument();
      expect(api.requests('GET /api/v1/dispatcher/overview')).toHaveLength(1);
      await vi.advanceTimersByTimeAsync(7000);
      await waitFor(() => {
        expect(api.requests('GET /api/v1/dispatcher/overview')).toHaveLength(2);
      });
    } finally {
      vi.useRealTimers();
    }
  });

  it('pages the log to older lines and Refresh loads only the newest page', async () => {
    const line = (id: string, message: string) => ({
      id,
      at: AT,
      level: 'info',
      message,
      runId: null,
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
    await userEvent.click(await screen.findByRole('button', { name: 'Show the log' }));
    const dialog = await screen.findByRole('dialog', { name: 'Dispatcher log' });
    expect(await within(dialog).findByText('started ARC-0001')).toBeInTheDocument();
    expect(queryOf(api.requests('GET /api/v1/dispatcher/log'), 0).get('level')).toBe('info');
    await userEvent.click(within(dialog).getByRole('button', { name: 'Older lines' }));
    expect(await within(dialog).findByText('claimed ARC-0001')).toBeInTheDocument();
    expect(queryOf(api.requests('GET /api/v1/dispatcher/log'), 1).get('before')).toBe('cursor-1');
    expect(within(dialog).queryByRole('button', { name: 'Older lines' })).not.toBeInTheDocument();
    expect(within(dialog).getByRole('list', { name: 'Log lines' })).toHaveFocus();
    await userEvent.click(within(dialog).getByRole('button', { name: 'Refresh' }));
    await waitFor(() => {
      expect(within(dialog).queryByText('claimed ARC-0001')).not.toBeInTheDocument();
    });
    const requests = api.requests('GET /api/v1/dispatcher/log');
    expect(requests).toHaveLength(3);
    expect(queryOf(requests, 2).get('before')).toBeNull();
    await userEvent.click(within(dialog).getByRole('button', { name: 'Close' }));
    expect(screen.queryByRole('dialog', { name: 'Dispatcher log' })).not.toBeInTheDocument();
    expect(screen.getByRole('dialog', { name: 'Dispatcher' })).toBeInTheDocument();
  });

  it('filters the log by level and subject', async () => {
    const { api } = renderOverview({
      'GET /api/v1/dispatcher/log': () => json(200, { items: [], next: null }),
    });
    await userEvent.click(await screen.findByRole('button', { name: 'Show the log' }));
    const dialog = await screen.findByRole('dialog', { name: 'Dispatcher log' });
    expect(await within(dialog).findByText('No lines.')).toBeInTheDocument();
    await choose(within(dialog).getByLabelText('Level'), 'error and above');
    await userEvent.type(within(dialog).getByLabelText('Ticket or question'), 'ARC-0007');
    await userEvent.click(within(dialog).getByRole('button', { name: 'Filter' }));
    await waitFor(() => {
      const query = queryOf(api.requests('GET /api/v1/dispatcher/log'), -1);
      expect([query.get('level'), query.get('subject')]).toEqual(['error', 'ARC-0007']);
    });
  });

  it('offers the ticket and question keys of every project as the subject', async () => {
    const { api } = renderOverview({
      'GET /api/v1/dispatcher/log': () => json(200, { items: [], next: null }),
      ...knownValueRoutes(),
    });
    await userEvent.click(await screen.findByRole('button', { name: 'Show the log' }));
    const dialog = within(await screen.findByRole('dialog', { name: 'Dispatcher log' }));
    const subject = dialog.getByRole('combobox', { name: 'Ticket or question' });
    await userEvent.type(subject, 'store');
    const keys = dialog.getByRole('listbox', { name: 'Ticket or question' });
    await waitFor(() => {
      expect(optionNames(keys)).toEqual(['ARC-Q0001 Which store?']);
    });
    await userEvent.keyboard('{ArrowDown}{Enter}{Enter}');
    await waitFor(() => {
      const query = queryOf(api.requests('GET /api/v1/dispatcher/log'), -1);
      expect(query.get('subject')).toBe('ARC-Q0001');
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

  it('says why the list reloads when another save came first', async () => {
    renderOverview({
      'GET /api/v1/dispatcher/suggestions': () => json(200, list({ items: [suggestion()] })),
      'POST /api/v1/dispatcher/suggestions/0123456789abcdef/apply': () =>
        problem(409, 'version-conflict', 'reload'),
    });
    await userEvent.click(await screen.findByRole('button', { name: 'Apply' }));
    expect(
      await screen.findByText(
        'Someone saved the configuration meanwhile; the suggestions were worked out again.',
      ),
    ).toBeInTheDocument();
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
