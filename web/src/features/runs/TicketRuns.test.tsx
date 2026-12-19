import { screen, waitFor, within } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { describe, expect, it, vi } from 'vitest';
import { boardServer } from '../../test/boardServer';
import { group, report } from '../../test/costsFixture';
import { costKeys } from '../costs/queries';
import { json, problem, type Handler } from '../../test/fakeApi';
import { renderApp } from '../../test/renderApp';
import {
  MERGE_ID,
  SHOT_ID,
  WORK_ID,
  assistantEvent,
  dispatchRun,
  logEvent,
  logPage,
  runDetail,
  textBlock,
  toolResultEvent,
  toolUse,
} from '../../test/runFixtures';
import type { Dispatch, Run } from './queries';
import { OUTPUT_POLL_MS } from './queries';

const KEY = 'ARC-0001';

interface Page {
  lines: readonly unknown[];
  lastSeq: number;
  finished: boolean;
  more?: boolean;
}

function pages(...served: Page[]): Handler {
  const queue = [...served];
  return () => {
    const page = queue.shift() ?? { lines: [], lastSeq: 0, finished: false };
    return json(200, { more: false, ...page });
  };
}

const say = (seq: number, text: string) =>
  logEvent(seq, assistantEvent([textBlock(text)], `m${String(seq)}`));

const FINISHED_PAGE: Page = logPage([
  say(1, 'Reading the login code'),
  logEvent(2, assistantEvent([toolUse('c1', 'Bash', { command: 'cargo test --workspace' })], 'm2')),
  logEvent(3, toolResultEvent('c1', 'exit 1', true)),
]);

function serve(runs: Run[], transcripts: Record<string, Handler> = {}) {
  const server = boardServer();
  server.api.set('GET /api/v1/runs', () => json(200, { items: runs }));
  for (const [id, handler] of Object.entries(transcripts)) {
    server.api.set(`GET /api/v1/runs/${id}/log`, handler);
    server.api.set(`GET /api/v1/runs/${id}`, () => json(200, runDetail({ id })));
  }
  return server;
}

async function openRunsTab(name: RegExp | string = /^Runs/) {
  const backlog = await screen.findByRole('region', { name: 'Backlog' });
  await userEvent.click(await within(backlog).findByRole('button', { name: /ARC-0001/ }));
  const panel = await screen.findByRole('dialog', { name: `Ticket ${KEY}` });
  await userEvent.click(await within(panel).findByRole('tab', { name: /^Activity/ }));
  await userEvent.click(await within(panel).findByRole('tab', { name }));
  return within(await within(panel).findByRole('tabpanel', { name }));
}

function mergeRun(): Run {
  const dispatch: Dispatch | null | undefined = dispatchRun().dispatch;
  return dispatchRun({
    id: MERGE_ID,
    status: 'failed',
    dispatch: dispatch ? { ...dispatch, kind: 'merge' } : null,
    result: {
      abort: { category: 'max-turns', reason: 'Stopped after 40 turns' },
      usage: { costUsd: 0.2, inputTokens: 500, outputTokens: 100, models: [] },
    },
  });
}

describe('ticket Runs tab', () => {
  it('says so when the ticket has no run', async () => {
    serve([]);
    renderApp('/board');
    const runs = await openRunsTab('Runs');
    expect(await runs.findByText('No runs for this ticket yet.')).toBeInTheDocument();
  });

  it('shows the seat of a team member run in its head', async () => {
    serve(
      [
        dispatchRun({
          team: { role: 'reviewer', slot: 1, round: 1, step: 'review', focus: 'security' },
        }),
      ],
      {
        [WORK_ID]: pages(FINISHED_PAGE),
      },
    );
    renderApp('/board');
    const runs = await openRunsTab(/^Runs \(1\)$/);
    const [work] = await runs.findAllByRole('region', { name: /^Run / });
    if (!work) throw new Error('one run expected');
    expect(within(work).getByText('Reviewing (security)')).toBeInTheDocument();
  });

  it('counts the runs and lists them with badge, cost, tokens and abort reason', async () => {
    const server = serve([dispatchRun(), mergeRun()], {
      [WORK_ID]: pages(FINISHED_PAGE),
      [MERGE_ID]: pages(FINISHED_PAGE),
    });
    renderApp('/board');
    const runs = await openRunsTab(/^Runs \(2\)$/);
    expect(screen.getByRole('tab', { name: 'Activity (2)' })).toBeInTheDocument();
    const [work, merge] = await runs.findAllByRole('region', { name: /^Run / });
    if (!work || !merge) throw new Error('two runs expected');
    expect(within(work).getByText('Succeeded')).toBeInTheDocument();
    const head = within(work).getByRole('button', { name: /Work run of/ });
    expect(head).toHaveAttribute('aria-expanded', 'true');
    expect(within(head).getByText(/\$0\.43/)).toBeInTheDocument();
    expect(within(head).getByText(/15\.5k tokens/)).toBeInTheDocument();
    expect(within(head).getByText(/sonnet-5/)).toBeInTheDocument();
    expect(within(merge).getByText('Failed: Turn limit')).toBeInTheDocument();
    expect(within(merge).getByText('Merge session')).toBeInTheDocument();
    expect(within(merge).getByRole('button')).toHaveAttribute('aria-expanded', 'false');
    expect(within(merge).queryByText('Stopped after 40 turns')).not.toBeInTheDocument();
    await userEvent.click(within(merge).getByRole('button'));
    expect(await within(merge).findByText('Stopped after 40 turns')).toBeInTheDocument();
    const urls = server.api.requests('GET /api/v1/runs').map((request) => request.url);
    expect(urls.some((url) => url.includes(`ticketKey=${KEY}`))).toBe(true);
  });

  it('shows settings, prompt, transcript, denied tools, screenshot and usage of an open run', async () => {
    serve([dispatchRun()], { [WORK_ID]: pages(FINISHED_PAGE) });
    renderApp('/board');
    const runs = await openRunsTab(/^Runs/);
    const chips = await runs.findByRole('list', { name: 'Settings of the run' });
    expect(within(chips).getByText('Profile standard')).toBeInTheDocument();
    expect(within(chips).getByText('40 turns max')).toBeInTheDocument();
    expect(await runs.findByText('Fix the login of ARC-0001')).toBeInTheDocument();

    const transcript = await runs.findByRole('region', { name: 'Transcript' });
    expect(await within(transcript).findByText('Reading the login code')).toBeInTheDocument();
    const call = within(transcript).getByRole('button', { name: /Bash.*cargo test --workspace/ });
    expect(within(call).getByText('Failed')).toBeInTheDocument();
    expect(call).toHaveAttribute('aria-expanded', 'false');
    await userEvent.click(call);
    expect(within(transcript).getByText('exit 1')).toBeInTheDocument();

    const denied = await runs.findByRole('region', { name: 'Denied tools' });
    expect(within(denied).getByText('Bash')).toBeInTheDocument();
    expect(within(denied).getByText(/2/)).toBeInTheDocument();

    const thumb = await runs.findByRole('button', { name: 'Screenshot 1 of 1' });
    expect(thumb.querySelector('img')).toHaveAttribute(
      'src',
      `/api/v1/runs/${WORK_ID}/screenshots/${SHOT_ID}`,
    );
    await userEvent.click(thumb);
    expect(runs.getByRole('img', { name: 'Screenshot 1' })).toBeInTheDocument();
    await userEvent.click(runs.getByRole('button', { name: 'Close screenshot' }));
    expect(runs.queryByRole('img', { name: 'Screenshot 1' })).not.toBeInTheDocument();

    const usage = runs.getByRole('region', { name: 'Usage' });
    expect(within(usage).getByText(/12\.4k in, 3\.1k out, 80k cache read/)).toBeInTheDocument();
  });

  it('lists every model when more than one was used', async () => {
    const run = dispatchRun();
    if (run.result?.usage) {
      run.result.usage.models = [
        { model: 'claude-sonnet-5', costUsd: 0.3, inputTokens: 100 },
        { model: 'claude-haiku-5', costUsd: 0.13, inputTokens: 50 },
      ];
    }
    serve([run], { [WORK_ID]: pages(FINISHED_PAGE) });
    renderApp('/board');
    const runs = await openRunsTab(/^Runs/);
    const usage = await runs.findByRole('region', { name: 'Usage' });
    expect(within(usage).getByText('haiku-5')).toBeInTheDocument();
    expect(within(usage).getByText(/50 in, \$0\.13/)).toBeInTheDocument();
  });

  it('renders several steps of one log line without duplicate keys', async () => {
    const errors = vi.spyOn(console, 'error').mockImplementation(() => undefined);
    serve([dispatchRun()], {
      [WORK_ID]: pages(
        logPage([
          logEvent(
            4,
            assistantEvent([
              textBlock('First of line four'),
              toolUse('t4', 'Bash', { command: 'Second of line four' }),
            ]),
          ),
        ]),
      ),
    });
    renderApp('/board');
    const runs = await openRunsTab(/^Runs/);
    const transcript = await runs.findByRole('region', { name: 'Transcript' });
    expect(await within(transcript).findByText('First of line four')).toBeInTheDocument();
    expect(within(transcript).getByText('Second of line four')).toBeInTheDocument();
    expect(errors.mock.calls.flat().join(' ')).not.toContain('same key');
    errors.mockRestore();
  });

  it('keeps reading a finished run while the server says more follows', async () => {
    const server = serve([dispatchRun()], {
      [WORK_ID]: pages(
        { lines: [say(1, 'before the shot')], lastSeq: 1, finished: false, more: true },
        { lines: [say(2, 'after the shot')], lastSeq: 2, finished: true },
      ),
    });
    renderApp('/board');
    const runs = await openRunsTab(/^Runs/);
    expect(await runs.findByText('after the shot')).toBeInTheDocument();
    expect(runs.getByText('before the shot')).toBeInTheDocument();
    const route = `GET /api/v1/runs/${WORK_ID}/log`;
    expect(server.api.requests(route)).toHaveLength(2);
  });

  it('asks for the biggest page the daemon gives, so a long run needs one request', async () => {
    const server = serve([dispatchRun()], { [WORK_ID]: pages(FINISHED_PAGE) });
    renderApp('/board');
    const runs = await openRunsTab(/^Runs/);
    expect(await runs.findByText('Reading the login code')).toBeInTheDocument();
    const [request] = server.api.requests(`GET /api/v1/runs/${WORK_ID}/log`);
    const query = new URL(request?.url ?? '').searchParams;
    expect(query.get('limit')).toBe('50000');
    expect(query.get('raw')).toBe('false');
  });

  it('polls the transcript of an active run until it finished', async () => {
    const running = dispatchRun({ status: 'running', finishedAt: null, result: null });
    const server = serve([running], {
      [WORK_ID]: pages(
        { lines: [say(1, 'first')], lastSeq: 1, finished: false },
        { lines: [say(2, 'second')], lastSeq: 2, finished: false },
        { lines: [], lastSeq: 2, finished: true },
      ),
    });
    renderApp('/board');
    const runs = await openRunsTab(/^Runs/);
    expect(
      await runs.findByText('second', {}, { timeout: OUTPUT_POLL_MS * 3 }),
    ).toBeInTheDocument();
    expect(runs.getByText('first')).toBeInTheDocument();
    const route = `GET /api/v1/runs/${WORK_ID}/log`;
    await waitFor(
      () => {
        expect(server.api.requests(route)).toHaveLength(3);
      },
      { timeout: OUTPUT_POLL_MS * 3 },
    );
    const afters = server.api
      .requests(route)
      .map((request) => new URL(request.url).searchParams.get('after'));
    expect(afters).toEqual(['0', '1', '2']);
  });
});

describe('checks on the Runs tab', () => {
  it('shows the checks of a work run and that a failed required one sent the ticket back', async () => {
    const server = serve([dispatchRun()], { [WORK_ID]: pages(FINISHED_PAGE) });
    server.api.set(`GET /api/v1/runs/${WORK_ID}`, () =>
      json(
        200,
        runDetail({
          id: WORK_ID,
          checks: {
            requiredFailed: true,
            results: [
              {
                cwd: '.',
                run: 'cargo build',
                required: true,
                status: 'passed',
                code: 0,
                output: '',
                durationMs: 2_000,
              },
              {
                cwd: '.',
                run: 'cargo test',
                required: true,
                status: 'failed',
                code: 101,
                output: 'test a ... FAILED',
                durationMs: 61_000,
              },
              {
                cwd: 'web',
                run: 'npm run lint',
                required: false,
                status: 'skipped',
                code: null,
                output: '',
                durationMs: 0,
              },
            ],
          },
        }),
      ),
    );
    renderApp('/board');
    const runs = await openRunsTab(/^Runs/);
    const checks = await runs.findByRole('region', { name: 'Checks' });
    expect(within(checks).getByText('A required check failed.')).toBeInTheDocument();
    const items = within(checks).getAllByRole('listitem');
    expect(items.map((item) => item.className)).toEqual(['', 'run-check-fail', '']);
    expect(within(checks).getByText('required, passed, 2 s')).toBeInTheDocument();
    expect(within(checks).getByText('required, exit code 101, 1 min')).toBeInTheDocument();
    expect(within(checks).getByText('advisory, skipped')).toBeInTheDocument();
    await userEvent.click(within(checks).getByText('Output'));
    expect(within(checks).getByText('test a ... FAILED')).toBeVisible();
  });

  it('shows no checks for a run without them', async () => {
    serve([dispatchRun()], { [WORK_ID]: pages(FINISHED_PAGE) });
    renderApp('/board');
    const runs = await openRunsTab(/^Runs/);
    await runs.findByRole('region', { name: 'Usage' });
    expect(runs.queryByRole('region', { name: 'Checks' })).not.toBeInTheDocument();
  });
});

describe('ticket cost on the Runs tab', () => {
  const total = {
    runs: 2,
    costUsd: 0.4321,
    inputTokens: 1200,
    outputTokens: 340,
    cacheReadTokens: 9000,
    cacheWriteTokens: 150,
    runsWithoutCost: 0,
  };

  it('shows the total of the ticket by model and links to the costs page', async () => {
    const server = serve([dispatchRun()], { [WORK_ID]: pages(FINISHED_PAGE) });
    server.api.set('GET /api/v1/costs', () =>
      json(
        200,
        report({
          groupBy: 'model',
          total,
          items: [
            group('fake-opus', 'fake-opus', { runs: 2, costUsd: 0.4221, inputTokens: 1000 }),
            group('fake-haiku', 'fake-haiku', { runs: 2, costUsd: 0.01, inputTokens: 200 }),
          ],
        }),
      ),
    );
    renderApp('/board');
    const runs = await openRunsTab(/^Runs/);
    const cost = within(await runs.findByRole('region', { name: 'Cost of the ticket' }));
    expect(cost.getByText('$0.43')).toBeInTheDocument();
    expect(cost.getByText('1.5k in/out tokens')).toHaveAttribute(
      'title',
      expect.stringContaining('9000 cache read'),
    );
    expect(cost.getByText('2 runs')).toBeInTheDocument();
    expect(cost.getByText('fake-opus')).toBeInTheDocument();
    expect(cost.getByText('$0.42')).toBeInTheDocument();
    expect(cost.getByRole('link', { name: `Costs of ${KEY}` })).toHaveAttribute(
      'href',
      `/costs?ticket=${KEY}`,
    );
    const asked = server.api.requests('GET /api/v1/costs').map((request) => new URL(request.url));
    expect(asked[0]?.searchParams.get('ticketKey')).toBe(KEY);
    expect(asked[0]?.searchParams.get('groupBy')).toBe('model');
    expect(asked[0]?.searchParams.has('from')).toBe(false);
  });

  it('shows no total for a ticket without runs', async () => {
    const server = serve([]);
    server.api.set('GET /api/v1/costs', () => json(200, report({ groupBy: 'model' })));
    renderApp('/board');
    const runs = await openRunsTab('Runs');
    await runs.findByText('No runs for this ticket yet.');
    expect(screen.queryByRole('region', { name: 'Cost of the ticket' })).not.toBeInTheDocument();
  });

  it('shows no total when the costs hold no run of the ticket', async () => {
    const server = serve([dispatchRun()], { [WORK_ID]: pages(FINISHED_PAGE) });
    server.api.set('GET /api/v1/costs', () => json(200, report({ groupBy: 'model' })));
    const { queryClient } = renderApp('/board');
    const runs = await openRunsTab(/^Runs/);
    await runs.findByRole('region', { name: 'Usage' });
    await waitFor(() => {
      const state = queryClient.getQueryState(
        costKeys.report({ groupBy: 'model', ticketKey: KEY }),
      );
      expect(state?.status).toBe('success');
    });
    expect(screen.queryByRole('region', { name: 'Cost of the ticket' })).not.toBeInTheDocument();
  });

  it('says so when the cost could not be loaded', async () => {
    const server = serve([dispatchRun()], { [WORK_ID]: pages(FINISHED_PAGE) });
    server.api.set('GET /api/v1/costs', () => problem(500, 'internal', 'broke'));
    renderApp('/board');
    const runs = await openRunsTab(/^Runs/);
    expect(await runs.findByText('Could not load the cost.')).toBeInTheDocument();
  });
});
