import { QueryClientProvider } from '@tanstack/react-query';
import { act, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { MemoryRouter } from 'react-router';
import { beforeEach, describe, expect, it } from 'vitest';
import { createQueryClient } from '../../../app/queryClient';
import { fakeApi, json, problem } from '../../../test/fakeApi';
import { gate } from '../../../test/gate';
import {
  assistantEvent,
  logEvent,
  logPage,
  logText,
  textBlock,
  toolResultEvent,
  toolUse,
} from '../../../test/runFixtures';
import { layOutTimeline, TIMELINE_VIEW_HEIGHT } from '../../../test/timelineLayout';
import { formatDuration } from '../format';
import { OUTPUT_POLL_MS, OUTPUT_RETRY_MS } from '../queries';
import { CLAMP_LINES, RESULT_CHARS } from './TimelineRow';
import { DIFF_LINES } from './DiffView';
import { RunTimeline, STEP_ESTIMATE, WINDOW_FROM } from './RunTimeline';
import type { TeamMessage } from '../teamQueries';

const RUN = '0190a0b0-0000-7000-8000-0000000000f1';

type Page = ReturnType<typeof logPage>;

function show(
  page: Page,
  options: { active?: boolean; inTeam?: boolean; team?: readonly TeamMessage[] | 'refused' } = {},
) {
  const api = fakeApi({
    [`GET /api/v1/runs/${RUN}/log`]: () => json(200, page),
    [`GET /api/v1/runs/${RUN}/team-messages`]: () =>
      options.team === 'refused'
        ? problem(500, 'boom', 'broken')
        : json(200, { items: options.team ?? [], more: false }),
  });
  const view = render(
    <QueryClientProvider client={createQueryClient({ retry: false })}>
      <MemoryRouter>
        <RunTimeline runId={RUN} active={options.active ?? false} inTeam={options.inTeam ?? true} />
      </MemoryRouter>
    </QueryClientProvider>,
  );
  return { api, ...view };
}

function teamMessage(seq: number, overrides: Partial<TeamMessage> = {}): TeamMessage {
  return {
    id: `id-${String(seq)}`,
    seq,
    authorKind: 'person',
    kind: 'chat',
    body: `message ${String(seq)}`,
    createdAt: 1_500,
    ...overrides,
  };
}

const say = (seq: number, text: string) =>
  logEvent(seq, assistantEvent([textBlock(text)], `m${String(seq)}`));

const call = (seq: number, id: string, name: string, input: unknown) =>
  logEvent(seq, assistantEvent([toolUse(id, name, input)], `m${String(seq)}`));

async function transcript() {
  return within(await screen.findByRole('region', { name: 'Transcript' }));
}

function filter(name: RegExp | string) {
  return screen.getByRole('button', { name });
}

function stepHeads() {
  return screen.getAllByRole('button', { expanded: false }).filter((button) => {
    return button.classList.contains('rt-head');
  });
}

beforeEach(() => {
  layOutTimeline(STEP_ESTIMATE);
});

describe('RunTimeline steps', () => {
  it('shows what the agent said, as it said it', async () => {
    show(logPage([say(1, 'Reading the login code')]));
    const view = await transcript();
    expect(await view.findByText('Reading the login code')).toBeInTheDocument();
  });

  it('shows the prompt, the start and the end of a run', async () => {
    show(
      logPage([
        logEvent(1, { type: 'system', subtype: 'init', model: 'claude-sonnet-5' }),
        logEvent(2, { type: 'user', message: { content: 'Fix the login' } }),
        logEvent(3, {
          type: 'result',
          subtype: 'success',
          num_turns: 4,
          duration_ms: 65_000,
          total_cost_usd: 0.25,
        }),
      ]),
    );
    const view = await transcript();
    expect(await view.findByText('Claude starts (claude-sonnet-5)')).toBeInTheDocument();
    expect(view.getByText('Fix the login')).toBeInTheDocument();
    expect(view.getByText('Done')).toBeInTheDocument();
    expect(view.getByText(/4 turns \u00b7 1 min \u00b7 \$0\.25/)).toBeInTheDocument();
  });

  it('shows a run that ended with an error and says why', async () => {
    show(logPage([logEvent(1, { type: 'result', subtype: 'error_max_turns', is_error: true })]));
    const view = await transcript();
    expect(await view.findByText('Ended with an error')).toBeInTheDocument();
    expect(view.getByText('error_max_turns')).toBeInTheDocument();
  });

  it('keeps thinking closed until asked for', async () => {
    show(
      logPage([logEvent(1, assistantEvent([{ type: 'thinking', thinking: 'weighing options' }]))]),
    );
    const view = await transcript();
    const head = await view.findByRole('button', { name: /Thought/ });
    expect(head).toHaveAttribute('aria-expanded', 'false');
    expect(view.queryByText('weighing options')).not.toBeInTheDocument();
    await userEvent.click(head);
    expect(view.getByText('weighing options')).toBeInTheDocument();
  });

  it('shows the lines a program wrote that are no events, stderr as error', async () => {
    show(logPage([logText(1, 'booting'), logText(2, 'it broke', 'stderr')]));
    const view = await transcript();
    expect(await view.findByText('booting')).not.toHaveClass('error');
    expect(view.getByText('it broke')).toHaveClass('error');
  });

  it('shows the tokens of a message', async () => {
    show(
      logPage([
        logEvent(1, {
          type: 'assistant',
          message: {
            id: 'm1',
            content: [textBlock('counted')],
            usage: { input_tokens: 1200, output_tokens: 300 },
          },
        }),
      ]),
    );
    const view = await transcript();
    expect(await view.findByText('1.2k in, 300 out')).toBeInTheDocument();
  });

  it('cuts a long message until asked for it', async () => {
    const long = Array.from({ length: CLAMP_LINES + 5 }, (_, at) => `line ${String(at)}`).join(
      '\n',
    );
    show(logPage([say(1, long)]));
    const view = await transcript();
    const text = await view.findByText(/line 0/);
    expect(text).toHaveClass('clamped');
    const more = view.getByRole('button', { name: 'Show all' });
    expect(more).toHaveAttribute('aria-expanded', 'false');
    await userEvent.click(more);
    expect(text).not.toHaveClass('clamped');
    expect(view.getByRole('button', { name: 'Show less' })).toHaveAttribute(
      'aria-expanded',
      'true',
    );
  });
});

describe('RunTimeline tool calls', () => {
  it('shows a call by name and input summary, closed, and opens it to input and result', async () => {
    show(
      logPage([
        call(1, 'c1', 'Bash', { command: 'cargo test --workspace' }),
        logEvent(2, toolResultEvent('c1', '12 tests passed')),
      ]),
    );
    const view = await transcript();
    const head = await view.findByRole('button', { name: /Bash.*cargo test --workspace/ });
    expect(head).toHaveAttribute('aria-expanded', 'false');
    expect(view.queryByText('12 tests passed')).not.toBeInTheDocument();
    await userEvent.click(head);
    expect(head).toHaveAttribute('aria-expanded', 'true');
    const body = document.getElementById(head.getAttribute('aria-controls') ?? '');
    if (body === null) throw new Error('the step has no body');
    expect(within(body).getByRole('region', { name: 'Input' })).toHaveTextContent(
      'cargo test --workspace',
    );
    expect(within(body).getByRole('region', { name: 'Result' })).toHaveTextContent(
      '12 tests passed',
    );
    await userEvent.click(head);
    expect(view.queryByText('12 tests passed')).not.toBeInTheDocument();
  });

  it('shows how long a call took from the times the runner read its lines', async () => {
    const timed = (withTimes: boolean) =>
      logPage([
        logEvent(
          1,
          assistantEvent([toolUse('c1', 'Bash', { command: 'make' })], 'm1'),
          'stdout',
          withTimes ? 10_000 : undefined,
        ),
        logEvent(2, toolResultEvent('c1', 'ok'), 'stdout', withTimes ? 12_500 : undefined),
      ]);
    const first = show(timed(true));
    const head = await (await transcript()).findByRole('button', { name: /Bash/ });
    expect(head).toHaveAttribute('aria-expanded', 'false');
    expect(within(head).getByText(formatDuration(2500))).toBeInTheDocument();
    first.unmount();
    show(timed(false));
    const plain = await (await transcript()).findByRole('button', { name: /Bash/ });
    expect(within(plain).queryByText(formatDuration(2500))).not.toBeInTheDocument();
    expect(plain.querySelector('.rt-meta')).toBeNull();
  });

  it('marks a failed call and shows its result as an error', async () => {
    show(
      logPage([
        call(1, 'c1', 'Bash', { command: 'false' }),
        logEvent(2, toolResultEvent('c1', 'exit 1', true)),
      ]),
    );
    const view = await transcript();
    const head = await view.findByRole('button', { name: /Bash/ });
    expect(within(head).getByText('Failed')).toBeInTheDocument();
    await userEvent.click(head);
    expect(view.getByText('exit 1')).toHaveClass('error');
  });

  it('says that a call has no result yet', async () => {
    show(logPage([call(1, 'c1', 'Read', { file_path: 'a.rs' })]), { active: true });
    const view = await transcript();
    const head = await view.findByRole('button', { name: /Read/ });
    expect(within(head).getByText('No result yet')).toBeInTheDocument();
    await userEvent.click(head);
    expect(view.getByText('No result yet.')).toBeInTheDocument();
  });

  it('says so when a result is empty', async () => {
    show(
      logPage([call(1, 'c1', 'Bash', { command: 'true' }), logEvent(2, toolResultEvent('c1', ''))]),
    );
    const view = await transcript();
    await userEvent.click(await view.findByRole('button', { name: /Bash/ }));
    expect(view.getByText('(no output)')).toBeInTheDocument();
  });

  it('cuts a long result and shows the rest when asked', async () => {
    const result = 'r'.repeat(RESULT_CHARS + 500);
    show(
      logPage([
        call(1, 'c1', 'Bash', { command: 'dump' }),
        logEvent(2, toolResultEvent('c1', result)),
      ]),
    );
    const view = await transcript();
    await userEvent.click(await view.findByRole('button', { name: /Bash/ }));
    const section = within(view.getByRole('region', { name: 'Result' }));
    expect(section.getByText(/^r+$/).textContent).toHaveLength(RESULT_CHARS);
    await userEvent.click(
      section.getByRole('button', { name: `Show all ${String(result.length)} characters` }),
    );
    expect(section.getByText(/^r+$/).textContent).toHaveLength(result.length);
  });

  it('shows the input of a call that has no command as formatted JSON', async () => {
    show(
      logPage([call(1, 'c1', 'Custom', { alpha: 1 }), logEvent(2, toolResultEvent('c1', 'ok'))]),
    );
    const view = await transcript();
    await userEvent.click(await view.findByRole('button', { name: /Custom/ }));
    expect(view.getByRole('region', { name: 'Input' })).toHaveTextContent('"alpha": 1');
  });

  it('reads the server and tool of an MCP call', async () => {
    show(logPage([call(1, 'c1', 'mcp__github__create_issue', { title: 'Bug' })]));
    const view = await transcript();
    expect(await view.findByText('github \u00b7 create_issue')).toBeInTheDocument();
  });
});

describe('RunTimeline edits', () => {
  const edit = {
    file_path: 'src/login.ts',
    old_string: 'const a = 1;',
    new_string: 'const a = 2;\nconst b = 3;',
  };

  it('shows the lines an Edit changes as a diff, with the counts on the closed step', async () => {
    show(logPage([call(1, 'e1', 'Edit', edit), logEvent(2, toolResultEvent('e1', 'updated'))]));
    const view = await transcript();
    const head = await view.findByRole('button', { name: /Edit.*src\/login\.ts/ });
    expect(head).toHaveTextContent('+2');
    expect(head).toHaveTextContent('-1');
    await userEvent.click(head);
    const diff = view.getByRole('group', { name: 'Diff of src/login.ts' });
    const lines = Array.from(diff.querySelectorAll('.rt-diff-line')).map((line) => [
      line.className.replace('rt-diff-line ', ''),
      line.textContent,
    ]);
    expect(lines).toEqual([
      ['del', '-const a = 1;\n'],
      ['add', '+const a = 2;\n'],
      ['add', '+const b = 3;\n'],
    ]);
    expect(view.getByRole('region', { name: 'Result' })).toHaveTextContent('updated');
    expect(view.queryByRole('region', { name: 'Input' })).not.toBeInTheDocument();
  });

  it('shows a Write as a whole new file', async () => {
    show(logPage([call(1, 'w1', 'Write', { file_path: 'notes.md', content: 'a\nb' })]));
    const view = await transcript();
    await userEvent.click(await view.findByRole('button', { name: /Write/ }));
    const diff = view.getByRole('group', { name: 'Diff of notes.md' });
    expect(within(diff).getByText('whole file')).toBeInTheDocument();
    expect(diff.querySelectorAll('.rt-diff-line.add')).toHaveLength(2);
  });

  it('shows a MultiEdit as one diff of the file', async () => {
    show(
      logPage([
        call(1, 'm1', 'MultiEdit', {
          file_path: 'a.ts',
          edits: [
            { old_string: 'one', new_string: 'uno' },
            { old_string: 'two', new_string: 'dos' },
          ],
        }),
      ]),
    );
    const view = await transcript();
    await userEvent.click(await view.findByRole('button', { name: /MultiEdit/ }));
    const diff = view.getByRole('group', { name: 'Diff of a.ts' });
    expect(diff.querySelectorAll('.rt-diff-line.add')).toHaveLength(2);
    expect(diff.querySelectorAll('.rt-diff-line.del')).toHaveLength(2);
  });

  it('draws the first lines of a long diff and the rest when asked', async () => {
    const lines = DIFF_LINES + 50;
    const content = Array.from({ length: lines }, (_, at) => `row ${String(at)}`).join('\n');
    show(logPage([call(1, 'w1', 'Write', { file_path: 'big.txt', content })]));
    const view = await transcript();
    await userEvent.click(await view.findByRole('button', { name: /Write/ }));
    const diff = within(view.getByRole('group', { name: 'Diff of big.txt' }));
    expect(document.querySelectorAll('.rt-diff-line')).toHaveLength(DIFF_LINES);
    await userEvent.click(diff.getByRole('button', { name: 'Show 50 more lines' }));
    expect(document.querySelectorAll('.rt-diff-line')).toHaveLength(lines);
  });
});

describe('RunTimeline filters', () => {
  const steps = logPage([
    say(1, 'a word'),
    call(2, 'r1', 'Read', { file_path: 'a.rs' }),
    logEvent(3, toolResultEvent('r1', 'contents')),
    call(4, 'e1', 'Edit', { file_path: 'b.rs', old_string: 'x', new_string: 'y' }),
    logEvent(5, toolResultEvent('e1', 'ok')),
    call(6, 'b1', 'Bash', { command: 'false' }),
    logEvent(7, toolResultEvent('b1', 'exit 1', true)),
  ]);

  it('counts the steps of each kind', async () => {
    show(steps);
    await screen.findByText('a word');
    expect(filter(/^Text/)).toHaveTextContent('Text 1');
    expect(filter(/^Tools/)).toHaveTextContent('Tools 1');
    expect(filter(/^Edits/)).toHaveTextContent('Edits 1');
    expect(filter(/^Errors/)).toHaveTextContent('Errors 1');
    expect(screen.getByText('4 steps')).toBeInTheDocument();
    for (const name of [/^Text/, /^Tools/, /^Edits/, /^Errors/]) {
      expect(filter(name)).toHaveAttribute('aria-pressed', 'true');
    }
  });

  it('hides the steps of a kind and shows them again', async () => {
    show(steps);
    await screen.findByText('a word');
    await userEvent.click(filter(/^Tools/));
    expect(filter(/^Tools/)).toHaveAttribute('aria-pressed', 'false');
    expect(screen.queryByRole('button', { name: /Read/ })).not.toBeInTheDocument();
    expect(screen.getByRole('button', { name: /^Edit(?!s)/ })).toBeInTheDocument();
    expect(screen.getByText('3 steps')).toBeInTheDocument();
    await userEvent.click(filter(/^Text/));
    expect(screen.queryByText('a word')).not.toBeInTheDocument();
    await userEvent.click(filter(/^Tools/));
    expect(screen.getByRole('button', { name: /Read/ })).toBeInTheDocument();
  });

  it('can show the errors alone', async () => {
    show(steps);
    await screen.findByText('a word');
    for (const name of [/^Text/, /^Tools/, /^Edits/]) await userEvent.click(filter(name));
    expect(screen.getByText('1 step')).toBeInTheDocument();
    expect(screen.getByRole('button', { name: /Bash/ })).toBeInTheDocument();
    expect(screen.queryByRole('button', { name: /^Edit(?!s)/ })).not.toBeInTheDocument();
  });

  it('says so when no step matches', async () => {
    show(steps);
    await screen.findByText('a word');
    for (const name of [/^Text/, /^Tools/, /^Edits/, /^Errors/])
      await userEvent.click(filter(name));
    expect(screen.getByText('No step matches the filters.')).toBeInTheDocument();
    expect(screen.queryByRole('region', { name: 'Timeline' })).not.toBeInTheDocument();
  });

  it('opens and closes every shown step at once', async () => {
    show(steps);
    await screen.findByText('a word');
    await userEvent.click(screen.getByRole('button', { name: 'Expand all' }));
    expect(screen.getByText('contents')).toBeInTheDocument();
    expect(screen.getByText('exit 1')).toBeInTheDocument();
    await userEvent.click(screen.getByRole('button', { name: 'Collapse all' }));
    expect(screen.queryByText('contents')).not.toBeInTheDocument();
    expect(stepHeads().length).toBeGreaterThan(0);
  });
});

describe('RunTimeline agents', () => {
  const page = logPage([
    call(1, 'task1', 'Task', { description: 'Find the callers' }),
    logEvent(
      2,
      assistantEvent([textBlock('searching the code')], 'b', { parent_tool_use_id: 'task1' }),
    ),
    logEvent(3, toolResultEvent('task1', 'found three')),
    say(4, 'the main agent goes on'),
  ]);

  it('offers no agent choice for a run of one agent', async () => {
    show(logPage([say(1, 'alone')]));
    await screen.findByText('alone');
    expect(screen.queryByRole('radiogroup', { name: 'Agent' })).not.toBeInTheDocument();
  });

  it('shows the steps of one agent at a time, the main agent first', async () => {
    show(page);
    const choice = await screen.findByRole('radiogroup', { name: 'Agent' });
    expect(within(choice).getByRole('radio', { name: 'Main agent' })).toBeChecked();
    expect(screen.getByText('the main agent goes on')).toBeInTheDocument();
    expect(screen.queryByText('searching the code')).not.toBeInTheDocument();
    await userEvent.click(within(choice).getByRole('radio', { name: 'Find the callers' }));
    expect(screen.getByText('searching the code')).toBeInTheDocument();
    expect(screen.queryByText('the main agent goes on')).not.toBeInTheDocument();
    expect(screen.getByText('1 step')).toBeInTheDocument();
  });
});

describe('RunTimeline team messages', () => {
  const timed = () =>
    logPage([
      logEvent(1, assistantEvent([textBlock('first step')], 'm1'), 'stdout', 1_000),
      logEvent(2, assistantEvent([textBlock('second step')], 'm2'), 'stdout', 2_000),
    ]);

  it('shows the messages between the steps, with author and addressee', async () => {
    show(timed(), {
      team: [
        teamMessage(1, {
          authorKind: 'member',
          role: 'orchestrator',
          toRole: 'builder',
          toSlot: 1,
          body: 'Take the **tests**',
        }),
      ],
    });
    const view = await transcript();
    expect(await view.findByText('Orchestrator to Builder 2')).toBeInTheDocument();
    expect(await view.findByText('tests')).toContainHTML('<strong>tests</strong>');
    const rows = view.getAllByRole('listitem').map((row) => row.className);
    expect(rows).toEqual(['rt-row rt-row-say', 'rt-row rt-row-team', 'rt-row rt-row-say']);
    expect(view.getByText('3 steps')).toBeInTheDocument();
  });

  it('marks what the run wrote itself', async () => {
    show(timed(), {
      team: [
        teamMessage(1, { authorKind: 'member', role: 'builder', runId: RUN, body: 'mine' }),
        teamMessage(2, { authorKind: 'member', role: 'builder', runId: 'other', body: 'theirs' }),
      ],
    });
    const view = await transcript();
    const own = await view.findByText('Builder to everyone, this run');
    expect(own.closest('.rt-note')).toHaveClass('own');
    expect(view.getByText('Builder to everyone').closest('.rt-note')).not.toHaveClass('own');
  });

  it('cuts a long message until asked for', async () => {
    show(timed(), { team: [teamMessage(1, { body: 'line\n'.repeat(CLAMP_LINES + 1) })] });
    const view = await transcript();
    const user = userEvent.setup({ delay: null });
    const more = await view.findByRole('button', { name: 'Show all' });
    expect(more.previousElementSibling).toHaveClass('clamped');
    await user.click(more);
    expect(view.getByRole('button', { name: 'Show less' })).toBeInTheDocument();
    expect(view.getByRole('button', { name: 'Show less' }).previousElementSibling).not.toHaveClass(
      'clamped',
    );
  });

  it('reads no messages for a run outside a team', async () => {
    const { api } = show(timed(), { inTeam: false });
    const view = await transcript();
    await view.findByText('first step');
    expect(api.requests(`GET /api/v1/runs/${RUN}/team-messages`)).toHaveLength(0);
  });

  it('reads the messages again once the log has ended', async () => {
    const { api } = show(timed());
    await waitFor(() => {
      expect(api.requests(`GET /api/v1/runs/${RUN}/team-messages`).length).toBeGreaterThan(1);
    });
  });

  it('shows the messages of a run that logged nothing', async () => {
    show(logPage([]), { team: [teamMessage(1, { body: 'alone' })] });
    const view = await transcript();
    expect(await view.findByText('alone')).toBeInTheDocument();
    expect(view.queryByText('Nothing was logged.')).not.toBeInTheDocument();
  });

  it('says so when the messages cannot be loaded, and keeps the steps', async () => {
    show(timed(), { team: 'refused' });
    const view = await transcript();
    expect(await view.findByText('first step')).toBeInTheDocument();
    expect(await view.findByText('Could not load the team messages.')).toBeInTheDocument();
  });

  it('adds a message that arrives while the run goes on', async () => {
    const queue: TeamMessage[] = [];
    fakeApi({
      [`GET /api/v1/runs/${RUN}/log`]: () => json(200, timed()),
      [`GET /api/v1/runs/${RUN}/team-messages`]: () => json(200, { items: queue, more: false }),
    });
    const client = createQueryClient({ retry: false });
    render(
      <QueryClientProvider client={client}>
        <MemoryRouter>
          <RunTimeline runId={RUN} active inTeam />
        </MemoryRouter>
      </QueryClientProvider>,
    );
    const view = await transcript();
    await view.findByText('first step');
    queue.push(teamMessage(1, { body: 'news' }));
    await act(async () => {
      await client.invalidateQueries({ queryKey: ['run-team-messages'] });
    });
    expect(await view.findByText('news')).toBeInTheDocument();
  });
});

describe('RunTimeline states', () => {
  it('says that a finished run logged nothing', async () => {
    show(logPage([]));
    expect(await screen.findByText('Nothing was logged.')).toBeInTheDocument();
  });

  it('says it is loading, not that nothing was logged, until the first page is there', async () => {
    const held = gate();
    fakeApi({
      [`GET /api/v1/runs/${RUN}/log`]: async () => {
        await held.opened;
        return json(200, logPage([]));
      },
    });
    render(
      <QueryClientProvider client={createQueryClient({ retry: false })}>
        <RunTimeline runId={RUN} active={false} />
      </QueryClientProvider>,
    );
    expect(await screen.findByText('Loading the transcript...')).toBeInTheDocument();
    expect(screen.queryByText('Nothing was logged.')).not.toBeInTheDocument();
    expect(screen.queryByText('No lines yet.')).not.toBeInTheDocument();
    held.open();
    expect(await screen.findByText('Nothing was logged.')).toBeInTheDocument();
    expect(screen.queryByText('Loading the transcript...')).not.toBeInTheDocument();
  });

  it('says that a run which goes on has no lines yet', async () => {
    show({ lines: [], lastSeq: 0, finished: false, more: false }, { active: true });
    expect(await screen.findByText('No lines yet.')).toBeInTheDocument();
  });

  it('shows the reason when the daemon refuses the log', async () => {
    fakeApi({
      [`GET /api/v1/runs/${RUN}/log`]: () => problem(404, 'run-not-found', 'No such run.'),
    });
    render(
      <QueryClientProvider client={createQueryClient({ retry: false })}>
        <RunTimeline runId={RUN} active={false} />
      </QueryClientProvider>,
    );
    expect(await screen.findByRole('alert')).toHaveTextContent('No such run.');
  });

  it('says when the daemon cannot be reached, and tries again', async () => {
    let served = 0;
    fakeApi({
      [`GET /api/v1/runs/${RUN}/log`]: () => {
        served += 1;
        return served === 1
          ? problem(503, 'unavailable', 'down')
          : json(200, logPage([say(1, 'back')]));
      },
    });
    render(
      <QueryClientProvider client={createQueryClient({ retry: false })}>
        <RunTimeline runId={RUN} active={false} />
      </QueryClientProvider>,
    );
    expect(await screen.findByText('Cannot reach the transcript, retrying.')).toBeInTheDocument();
    expect(screen.queryByText('Nothing was logged.')).not.toBeInTheDocument();
    expect(screen.queryByText('Loading the transcript...')).not.toBeInTheDocument();
    expect(
      await screen.findByText('back', {}, { timeout: OUTPUT_RETRY_MS * 2 }),
    ).toBeInTheDocument();
    expect(screen.queryByText('Cannot reach the transcript, retrying.')).not.toBeInTheDocument();
  });
});

describe('RunTimeline pages', () => {
  it('shows a line that is cut at the end of a page only when its rest comes', async () => {
    const text = JSON.stringify(assistantEvent([textBlock('whole thought')]));
    const half = Math.floor(text.length / 2);
    const pages = [
      {
        lines: [{ seq: 1, stream: 'stdout', text: text.slice(0, half), continues: true }],
        lastSeq: 1,
        finished: false,
        more: false,
      },
      logPage([{ seq: 2, stream: 'stdout', text: text.slice(half) }]),
    ];
    fakeApi({ [`GET /api/v1/runs/${RUN}/log`]: () => json(200, pages.shift() ?? logPage([])) });
    render(
      <QueryClientProvider client={createQueryClient({ retry: false })}>
        <RunTimeline runId={RUN} active />
      </QueryClientProvider>,
    );
    expect(await screen.findByText('No lines yet.')).toBeInTheDocument();
    expect(screen.queryByText(/"type":"assistant"/)).not.toBeInTheDocument();
    expect(
      await screen.findByText('whole thought', {}, { timeout: OUTPUT_POLL_MS * 3 }),
    ).toBeInTheDocument();
    expect(document.querySelectorAll('.rt-raw')).toHaveLength(0);
  });

  it('puts a line of stderr after the line of stdout that was open before it', async () => {
    const text = JSON.stringify(assistantEvent([textBlock('whole thought')]));
    const half = Math.floor(text.length / 2);
    const pages = [
      {
        lines: [
          { seq: 1, stream: 'stdout', text: text.slice(0, half), continues: true },
          { seq: 2, stream: 'stderr', text: 'warn' },
        ],
        lastSeq: 2,
        finished: false,
        more: false,
      },
      logPage([{ seq: 3, stream: 'stdout', text: text.slice(half) }]),
    ];
    fakeApi({ [`GET /api/v1/runs/${RUN}/log`]: () => json(200, pages.shift() ?? logPage([])) });
    render(
      <QueryClientProvider client={createQueryClient({ retry: false })}>
        <RunTimeline runId={RUN} active />
      </QueryClientProvider>,
    );
    await screen.findByText('whole thought', {}, { timeout: OUTPUT_POLL_MS * 3 });
    const order = Array.from(document.querySelectorAll('.rt-row')).map((row) => row.className);
    expect(order).toEqual(['rt-row rt-row-say', 'rt-row rt-row-raw']);
    expect(screen.getByText('warn')).toBeInTheDocument();
  });

  it('keeps the rows it drew when a later page adds steps', async () => {
    const pages = [
      { ...logPage([say(1, 'first step')]), finished: false },
      logPage([say(2, 'second step')]),
    ];
    fakeApi({ [`GET /api/v1/runs/${RUN}/log`]: () => json(200, pages.shift() ?? logPage([])) });
    render(
      <QueryClientProvider client={createQueryClient({ retry: false })}>
        <RunTimeline runId={RUN} active />
      </QueryClientProvider>,
    );
    const first = await screen.findByText('first step');
    const row = first.closest('li');
    await screen.findByText('second step', {}, { timeout: OUTPUT_POLL_MS * 3 });
    expect(screen.getByText('first step').closest('li')).toBe(row);
  });
});

describe('RunTimeline keyboard', () => {
  const page = logPage([
    say(1, 'one'),
    call(2, 'c1', 'Read', { file_path: 'a' }),
    call(3, 'c2', 'Glob', { pattern: '*' }),
  ]);

  it('opens a step with Enter on its head', async () => {
    show(page);
    const head = await screen.findByRole('button', { name: /Read/ });
    head.focus();
    await userEvent.keyboard('{Enter}');
    expect(head).toHaveAttribute('aria-expanded', 'true');
  });

  it('moves between the steps with the arrows, Home and End', async () => {
    show(page);
    const first = await screen.findByRole('button', { name: /Read/ });
    const second = screen.getByRole('button', { name: /Glob/ });
    first.focus();
    await userEvent.keyboard('{ArrowDown}');
    expect(second).toHaveFocus();
    await userEvent.keyboard('{ArrowUp}');
    expect(first).toHaveFocus();
    await userEvent.keyboard('{End}');
    expect(second).toHaveFocus();
    await userEvent.keyboard('{Home}');
    expect(document.querySelector('[data-index="0"]')).toHaveFocus();
  });

  it('names the timeline as a region that can be focused', async () => {
    show(page);
    const timeline = await screen.findByRole('region', { name: 'Timeline' });
    expect(timeline).toHaveAttribute('tabindex', '0');
  });
});

describe('RunTimeline long runs', () => {
  const TOTAL = 2000;
  const many = logPage(
    Array.from({ length: TOTAL }, (_, at) => say(at + 1, `step ${String(at + 1)}`)),
  );

  function rows() {
    return document.querySelectorAll('.rt-row');
  }

  it('draws every step of a run up to the window size', async () => {
    show(
      logPage(
        Array.from({ length: WINDOW_FROM }, (_, at) => say(at + 1, `step ${String(at + 1)}`)),
      ),
    );
    await screen.findByText('step 1');
    expect(rows()).toHaveLength(WINDOW_FROM);
    expect(screen.getByText(`step ${String(WINDOW_FROM)}`)).toBeInTheDocument();
    expect(document.querySelector('[aria-setsize]')).toBeNull();
  });

  it('draws only a window of a longer run and says how many steps it has', async () => {
    show(many);
    expect(await screen.findByText(`${String(TOTAL)} steps`)).toBeInTheDocument();
    expect(rows().length).toBeGreaterThan(0);
    expect(rows().length).toBeLessThan(60);
    const first = rows()[0];
    expect(first).toHaveAttribute('aria-setsize', String(TOTAL));
    expect(screen.queryByText('step 1000')).not.toBeInTheDocument();
  });

  it('reaches the first, middle and last step by scrolling', async () => {
    show(many);
    const scroller = await screen.findByRole('region', { name: 'Timeline' });
    await screen.findByText(`${String(TOTAL)} steps`);
    const scrollTo = (top: number) => {
      scroller.scrollTop = top;
      fireEvent.scroll(scroller);
    };
    scrollTo(0);
    expect(await screen.findByText('step 1')).toBeInTheDocument();
    expect(screen.queryByText(`step ${String(TOTAL)}`)).not.toBeInTheDocument();
    expect(rows().length).toBeLessThan(60);
    scrollTo(STEP_ESTIMATE * (TOTAL / 2));
    expect(await screen.findByText(`step ${String(TOTAL / 2 + 1)}`)).toBeInTheDocument();
    expect(screen.queryByText('step 1')).not.toBeInTheDocument();
    scrollTo(STEP_ESTIMATE * TOTAL - TIMELINE_VIEW_HEIGHT);
    expect(await screen.findByText(`step ${String(TOTAL)}`)).toBeInTheDocument();
  });

  it('jumps to the last step with End, though it is not drawn', async () => {
    show(many);
    const scroller = await screen.findByRole('region', { name: 'Timeline' });
    await screen.findByText(`${String(TOTAL)} steps`);
    scroller.scrollTop = 0;
    fireEvent.scroll(scroller);
    const row = await screen.findByText('step 1');
    fireEvent.keyDown(row, { key: 'End' });
    expect(await screen.findByText(`step ${String(TOTAL)}`)).toBeInTheDocument();
    await waitFor(() => {
      expect(document.querySelector(`[data-index="${String(TOTAL - 1)}"]`)).toHaveFocus();
    });
  });

  it('keeps the focused step drawn and focused while the reader scrolls away', async () => {
    show(many);
    const scroller = await screen.findByRole('region', { name: 'Timeline' });
    await screen.findByText(`${String(TOTAL)} steps`);
    const scrollTo = (top: number) => {
      scroller.scrollTop = top;
      fireEvent.scroll(scroller);
    };
    scrollTo(0);
    const row = (await screen.findByText('step 1')).closest<HTMLElement>('[data-index]');
    const head = row?.querySelector<HTMLElement>('.rt-head') ?? row;
    if (!head) throw new Error('the first step has no row');
    act(() => {
      head.focus();
    });
    expect(head).toHaveFocus();
    scrollTo(STEP_ESTIMATE * (TOTAL / 2));
    expect(await screen.findByText(`step ${String(TOTAL / 2 + 1)}`)).toBeInTheDocument();
    expect(head).toBeInTheDocument();
    expect(head).toHaveFocus();
    scrollTo(STEP_ESTIMATE * TOTAL - TIMELINE_VIEW_HEIGHT);
    expect(await screen.findByText(`step ${String(TOTAL)}`)).toBeInTheDocument();
    expect(head).toBeInTheDocument();
    expect(head).toHaveFocus();
  });

  it('reaches the last step with End and the first with Home when steps are taller than the estimate', async () => {
    layOutTimeline(STEP_ESTIMATE * 3);
    show(many);
    const scroller = await screen.findByRole('region', { name: 'Timeline' });
    await screen.findByText(`${String(TOTAL)} steps`);
    scroller.scrollTop = 0;
    fireEvent.scroll(scroller);
    const first = (await screen.findByText('step 1')).closest<HTMLElement>('[data-index]');
    const head = first?.querySelector<HTMLElement>('.rt-head') ?? first;
    if (!head) throw new Error('the first step has no row');
    act(() => {
      head.focus();
    });
    fireEvent.keyDown(head, { key: 'End' });
    await waitFor(() => {
      expect(document.querySelector(`[data-index="${String(TOTAL - 1)}"]`)).toHaveFocus();
    });
    expect(document.activeElement).not.toBe(document.body);
    const last = document.querySelector<HTMLElement>(`[data-index="${String(TOTAL - 1)}"]`);
    if (!last) throw new Error('the last step is not drawn');
    fireEvent.keyDown(last, { key: 'Home' });
    await waitFor(() => {
      expect(document.querySelector('[data-index="0"]')).toHaveFocus();
    });
    expect(document.activeElement).not.toBe(document.body);
  });

  it('keeps a step focused before the run grew past the window drawn and focused', async () => {
    const held = gate();
    let requests = 0;
    const first = logPage(
      Array.from({ length: WINDOW_FROM }, (_, at) => say(at + 1, `step ${String(at + 1)}`)),
    );
    const rest = logPage(
      Array.from({ length: TOTAL - WINDOW_FROM }, (_, at) =>
        say(WINDOW_FROM + at + 1, `step ${String(WINDOW_FROM + at + 1)}`),
      ),
    );
    fakeApi({
      [`GET /api/v1/runs/${RUN}/log`]: async () => {
        requests += 1;
        if (requests === 1) return json(200, { ...first, finished: false });
        await held.opened;
        return json(200, rest);
      },
    });
    render(
      <QueryClientProvider client={createQueryClient({ retry: false })}>
        <RunTimeline runId={RUN} active />
      </QueryClientProvider>,
    );
    const row = (await screen.findByText('step 1')).closest<HTMLElement>('[data-index]');
    const head = row?.querySelector<HTMLElement>('.rt-head') ?? row;
    if (!head) throw new Error('the first step has no row');
    expect(document.querySelector('[aria-setsize]')).toBeNull();
    act(() => {
      head.focus();
    });
    held.open();
    expect(await screen.findByText(`${String(TOTAL)} steps`)).toBeInTheDocument();
    const scroller = screen.getByRole('region', { name: 'Timeline' });
    scroller.scrollTop = STEP_ESTIMATE * (TOTAL / 2);
    fireEvent.scroll(scroller);
    expect(await screen.findByText(`step ${String(TOTAL / 2 + 1)}`)).toBeInTheDocument();
    expect(document.querySelector('[aria-setsize]')).not.toBeNull();
    expect(head).toBeInTheDocument();
    expect(head).toHaveFocus();
  });

  it('follows the newest step of a run that goes on', async () => {
    show({ ...many, finished: false }, { active: true });
    expect(await screen.findByText(`step ${String(TOTAL)}`)).toBeInTheDocument();
    const scroller = screen.getByRole('region', { name: 'Timeline' });
    expect(scroller.scrollTop).toBeGreaterThanOrEqual(STEP_ESTIMATE * TOTAL - TIMELINE_VIEW_HEIGHT);
  });

  it('keeps a finished run at its start', async () => {
    show(many, { active: false });
    await screen.findByText(`${String(TOTAL)} steps`);
    const scroller = screen.getByRole('region', { name: 'Timeline' });
    expect(scroller.scrollTop).toBe(0);
  });
});
