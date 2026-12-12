import { act, fireEvent, screen, waitFor, within } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { beforeEach, describe, expect, it } from 'vitest';
import { FakeEventSource } from '../../test/eventSource';
import { fakeApi, json, problem, type Handler } from '../../test/fakeApi';
import { layOutLog } from '../../test/logLayout';
import { renderApp } from '../../test/renderApp';
import { LINE_ESTIMATE, WINDOW_FROM } from './RunLines';
import { FINISHED_MESSAGE, GONE_MESSAGE } from './RunsSection';
import { OUTPUT_PAGE, OUTPUT_POLL_MS, type OutputLine, type Run } from './queries';

const BUILD_ID = '0190a0b0-0000-7000-8000-0000000000a1';
const TEST_ID = '0190a0b0-0000-7000-8000-0000000000a2';

interface Page {
  lines: OutputLine[];
  finished: boolean;
  more?: boolean;
}

function run(overrides: Partial<Run> = {}): Run {
  return {
    id: BUILD_ID,
    label: 'cargo build',
    status: 'running',
    createdAt: 1_000,
    startedAt: 1_000,
    version: 2,
    ...overrides,
  };
}

function line(seq: number, text: string, stream: OutputLine['stream'] = 'stdout'): OutputLine {
  return { seq, stream, text };
}

// Serves the pages of one run in order, then an empty unfinished page.
function pages(...served: Page[]): Handler {
  const queue = [...served];
  return (request) => {
    const after = Number(new URL(request.url).searchParams.get('after') ?? 0);
    const next = queue.shift();
    if (!next) return json(200, { lines: [], lastSeq: after, finished: false, more: false });
    return json(200, { lastSeq: next.lines.at(-1)?.seq ?? after, more: false, ...next });
  };
}

function outputRoute(id: string) {
  return `GET /api/v1/runs/${id}/log`;
}

// In-memory daemon for the runs routes.
function runsServer(runs: Run[], output: Record<string, Handler> = {}) {
  let items = runs;
  const api = fakeApi({
    'GET /api/v1/runs': () => json(200, { items }),
    [`POST /api/v1/runs/${BUILD_ID}/cancel`]: () => json(202, items[0]),
    ...Object.fromEntries(
      Object.entries(output).map(([id, handler]) => [outputRoute(id), handler]),
    ),
  });
  return {
    api,
    update(next: Run[]) {
      items = next;
    },
  };
}

function runList() {
  return screen.findByRole('list', { name: 'Runs' });
}

async function open(label: RegExp) {
  await userEvent.click(within(await runList()).getByRole('button', { name: label }));
}

function afters(api: ReturnType<typeof fakeApi>, id: string) {
  return api.requests(outputRoute(id)).map((request) => {
    const query = new URL(request.url).searchParams;
    return `${query.get('after') ?? ''}/${query.get('limit') ?? ''}`;
  });
}

describe('RunsSection', () => {
  beforeEach(() => {
    layOutLog(LINE_ESTIMATE);
  });

  it('lists runs with their status on the dashboard', async () => {
    runsServer([
      run(),
      run({ id: TEST_ID, label: 'cargo test', status: 'failed', exitCode: 3, finishedAt: 4_000 }),
    ]);
    renderApp('/dashboard');
    const list = await runList();
    expect(within(list).getByText('cargo build')).toBeInTheDocument();
    expect(within(list).getByText('Running')).toBeInTheDocument();
    expect(within(list).getByText('Failed')).toBeInTheDocument();
    expect(within(list).getByText('exit 3')).toBeInTheDocument();
    expect(within(list).getByText('3 s')).toBeInTheDocument();
  });

  it('explains how to start a run when there is none', async () => {
    runsServer([]);
    renderApp('/dashboard');
    expect(await screen.findByText(/nullradix run start/)).toBeInTheDocument();
  });

  it('follows the output of the chosen run and stops once it finished', async () => {
    const server = runsServer([run()], {
      [BUILD_ID]: pages(
        { lines: [line(1, 'compiling'), line(2, 'warning: unused', 'stderr')], finished: false },
        { lines: [line(3, 'done')], finished: false },
        { lines: [], finished: true },
      ),
    });
    renderApp('/dashboard');
    await open(/cargo build/);
    const output = await screen.findByRole('region', { name: 'cargo build' });
    expect(
      await within(output).findByText('done', {}, { timeout: OUTPUT_POLL_MS * 3 }),
    ).toBeInTheDocument();
    expect(within(output).getByText('warning: unused')).toHaveClass('stderr');
    await waitFor(
      () => {
        expect(afters(server.api, BUILD_ID)).toHaveLength(3);
      },
      { timeout: OUTPUT_POLL_MS * 4 },
    );
    await act(() => new Promise((resolve) => setTimeout(resolve, OUTPUT_POLL_MS + 300)));
    const limit = String(OUTPUT_PAGE);
    expect(afters(server.api, BUILD_ID)).toEqual([`0/${limit}`, `2/${limit}`, `3/${limit}`]);
    expect(within(output).queryByRole('button', { name: 'Cancel run' })).not.toBeInTheDocument();
  });

  it('takes the cancel button away once the timeline says the run ended', async () => {
    const server = runsServer([run()]);
    server.api.set(outputRoute(BUILD_ID), (request) => {
      const timeline = new URL(request.url).searchParams.get('raw') === 'false';
      const lines = [{ seq: 1, stream: 'stdout', text: 'plain line' }];
      return json(200, { lines, lastSeq: 1, finished: timeline, more: false });
    });
    renderApp('/dashboard');
    await open(/cargo build/);
    const output = await screen.findByRole('region', { name: 'cargo build' });
    expect(await within(output).findByRole('button', { name: 'Cancel run' })).toBeInTheDocument();
    await userEvent.click(within(output).getByRole('radio', { name: 'Timeline' }));
    await waitFor(() => {
      expect(within(output).queryByRole('button', { name: 'Cancel run' })).not.toBeInTheDocument();
    });
  });

  it('shows the chosen run as a timeline of its events and back as plain output', async () => {
    const event = {
      type: 'assistant',
      message: { id: 'm1', content: [{ type: 'text', text: 'Reading the code' }] },
    };
    const server = runsServer([run({ status: 'succeeded', exitCode: 0, finishedAt: 2_000 })]);
    server.api.set(outputRoute(BUILD_ID), (request) => {
      const query = new URL(request.url).searchParams;
      const lines =
        query.get('raw') === 'false'
          ? [{ seq: 1, stream: 'stdout', event }]
          : [{ seq: 1, stream: 'stdout', text: 'plain line' }];
      return json(200, { lines, lastSeq: 1, finished: true, more: false });
    });
    renderApp('/dashboard');
    await open(/cargo build/);
    const output = await screen.findByRole('region', { name: 'cargo build' });
    expect(await within(output).findByText('plain line')).toBeInTheDocument();
    const views = within(output).getByRole('radiogroup', { name: 'View' });
    expect(within(views).getByRole('radio', { name: 'Output' })).toBeChecked();
    await userEvent.click(within(views).getByRole('radio', { name: 'Timeline' }));
    expect(await within(output).findByText('Reading the code')).toBeInTheDocument();
    expect(within(output).queryByText('plain line')).not.toBeInTheDocument();
    await userEvent.click(within(views).getByRole('radio', { name: 'Output' }));
    expect(await within(output).findByText('plain line')).toBeInTheDocument();
  });

  it('asks for the raw form and shows every line exactly as the daemon sent it', async () => {
    const exact = [
      '{"id":18446744073709551615,"big":9007199254740993,"n":1.0,"x":1e2}',
      '{"10":"a","2":"b","1":"c"}',
      String.raw`{"s":"\u00e9 \/ \u0041","dup":1,"dup":2}`,
      '   {"a" :  1}   ',
      'plain  text   with  spaces ',
    ];
    const server = runsServer([run()], {
      [BUILD_ID]: pages({ lines: exact.map((text, at) => line(at + 1, text)), finished: true }),
    });
    renderApp('/dashboard');
    await open(/cargo build/);
    const output = await screen.findByRole('region', { name: 'cargo build' });
    await waitFor(() => {
      expect(output.querySelectorAll('.run-line')).toHaveLength(exact.length);
    });
    const shown = [...output.querySelectorAll('.run-line')].map((row) => row.textContent);
    expect(shown).toEqual(exact);
    const [request] = server.api.requests(outputRoute(BUILD_ID));
    expect(new URL(request?.url ?? '').searchParams.get('raw')).toBe('true');
  });

  it('stops with an error when the raw log has a line without text, skipping none', async () => {
    const server = runsServer([run()], {
      [BUILD_ID]: () =>
        json(200, {
          lines: [
            { seq: 1, stream: 'stdout', text: 'fine' },
            { seq: 2, stream: 'stdout', event: { type: 'user' } },
          ],
          lastSeq: 2,
          finished: false,
          more: false,
        }),
    });
    renderApp('/dashboard');
    await open(/cargo build/);
    const output = await screen.findByRole('region', { name: 'cargo build' });
    expect(await within(output).findByText('Could not load the output.')).toBeInTheDocument();
    expect(within(output).queryByText(/retrying/)).not.toBeInTheDocument();
    expect(within(output).queryByText('fine')).not.toBeInTheDocument();
    await act(() => new Promise((resolve) => setTimeout(resolve, OUTPUT_POLL_MS + 300)));
    expect(server.api.requests(outputRoute(BUILD_ID))).toHaveLength(1);
  });

  it('asks again at once while the daemon says more waits, not after a pause', async () => {
    const server = runsServer([run()], {
      [BUILD_ID]: pages(
        { lines: [line(1, 'first'), line(2, 'second')], finished: false, more: true },
        { lines: [line(3, 'third')], finished: true },
      ),
    });
    renderApp('/dashboard');
    await open(/cargo build/);
    const output = await screen.findByRole('region', { name: 'cargo build' });
    expect(
      await within(output).findByText('third', {}, { timeout: OUTPUT_POLL_MS / 2 }),
    ).toBeVisible();
    const limit = String(OUTPUT_PAGE);
    expect(afters(server.api, BUILD_ID)).toEqual([`0/${limit}`, `2/${limit}`]);
    expect(limit).toBe('50000');
  });

  it('keeps every line of a log longer than the pages and the old limit', async () => {
    // pages above the asked size keep the test short; the log crosses the window size on the second
    const total = WINDOW_FROM + 1000;
    const all = Array.from({ length: total }, (_, at) => line(at + 1, `out ${String(at + 1)}`));
    const served = [
      { lines: all.slice(0, 3000), finished: false, more: true },
      { lines: all.slice(3000), finished: true },
    ];
    runsServer([run()], { [BUILD_ID]: pages(...served) });
    renderApp('/dashboard');
    await open(/cargo build/);
    const output = await screen.findByRole('region', { name: 'cargo build' });
    expect(await within(output).findByText(`out ${String(total)}`)).toBeInTheDocument();
    const view = within(output).getByRole('log', { name: 'Output of cargo build' });
    expect(view).toHaveAccessibleDescription(`${String(total)} lines`);
    expect(within(output).queryByText(/not shown/)).not.toBeInTheDocument();
    expect(view.querySelectorAll('.run-line').length).toBeLessThan(100);
    view.scrollTop = 0;
    fireEvent.scroll(view);
    expect(within(output).getByText('out 1')).toBeInTheDocument();
  });

  it('starts empty when switching to another run', async () => {
    runsServer([run(), run({ id: TEST_ID, label: 'cargo test' })], {
      [BUILD_ID]: pages({ lines: [line(1, 'build line')], finished: true }),
      [TEST_ID]: pages({ lines: [line(1, 'test line')], finished: true }),
    });
    renderApp('/dashboard');
    await open(/cargo build/);
    expect(await screen.findByText('build line')).toBeInTheDocument();
    await open(/cargo test/);
    const output = await screen.findByRole('region', { name: 'cargo test' });
    expect(await within(output).findByText('test line')).toBeInTheDocument();
    expect(screen.queryByText('build line')).not.toBeInTheDocument();
  });

  it('stops following a run the daemon no longer knows', async () => {
    const server = runsServer([run()], {
      [BUILD_ID]: () => problem(404, 'run-not-found', 'gone'),
    });
    renderApp('/dashboard');
    await open(/cargo build/);
    expect(await screen.findByText(GONE_MESSAGE)).toBeInTheDocument();
    await act(() => new Promise((resolve) => setTimeout(resolve, OUTPUT_POLL_MS + 300)));
    expect(server.api.requests(outputRoute(BUILD_ID))).toHaveLength(1);
  });

  it('closes on a second click or Close and hands focus back to the row', async () => {
    runsServer([run()], { [BUILD_ID]: pages() });
    renderApp('/dashboard');
    await open(/cargo build/);
    const output = await screen.findByRole('region', { name: 'cargo build' });
    await userEvent.click(within(output).getByRole('button', { name: 'Close' }));
    expect(screen.queryByRole('region', { name: 'cargo build' })).not.toBeInTheDocument();
    expect(within(await runList()).getByRole('button', { name: /cargo build/ })).toHaveFocus();

    await open(/cargo build/);
    expect(await screen.findByRole('region', { name: 'cargo build' })).toBeInTheDocument();
    await open(/cargo build/);
    expect(screen.queryByRole('region', { name: 'cargo build' })).not.toBeInTheDocument();
  });

  it('cancels an active run and explains a run that already ended', async () => {
    const server = runsServer([run()], { [BUILD_ID]: pages() });
    renderApp('/dashboard');
    await open(/cargo build/);
    const output = await screen.findByRole('region', { name: 'cargo build' });
    await userEvent.click(within(output).getByRole('button', { name: 'Cancel run' }));
    await waitFor(() => {
      expect(server.api.requests(`POST /api/v1/runs/${BUILD_ID}/cancel`)).toHaveLength(1);
    });

    server.api.set(`POST /api/v1/runs/${BUILD_ID}/cancel`, () =>
      problem(409, 'run-finished', 'over'),
    );
    await userEvent.click(within(output).getByRole('button', { name: 'Cancel run' }));
    expect(await within(output).findByText(FINISHED_MESSAGE)).toBeInTheDocument();
  });

  it('updates the list when the change stream reports a run change', async () => {
    const server = runsServer([run()]);
    renderApp('/dashboard');
    await runList();
    await waitFor(() => {
      expect(FakeEventSource.instances).not.toHaveLength(0);
    });
    server.update([run({ status: 'succeeded', exitCode: 0, finishedAt: 2_000, version: 3 })]);
    act(() => {
      FakeEventSource.latest().emit(
        'change',
        { seq: 4, entity: 'run', entityId: BUILD_ID, op: 'update', at: 2 },
        '4',
      );
    });
    expect(await screen.findByText('Succeeded')).toBeInTheDocument();
  });
});
