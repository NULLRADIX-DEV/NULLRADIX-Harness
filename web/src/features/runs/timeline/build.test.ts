import { describe, expect, it } from 'vitest';
import {
  assistantEvent,
  logEvent,
  logText,
  textBlock,
  toolResultEvent,
  toolUse,
} from '../../../test/runFixtures';
import {
  MAX_JOINED,
  TimelineBuilder,
  buildTimeline,
  joinPieces,
  toolLabel,
  toolSummary,
  teamNotes,
  withTeam,
  type LogEntry,
  type TeamMessageInput,
} from './build';
import { MAIN_AGENT, filterOf } from './model';

function build(...entries: Parameters<typeof buildTimeline>[0]) {
  return buildTimeline(entries, true);
}

describe('joinPieces', () => {
  it('joins the pieces of a long line into one whole line with its event', () => {
    const text = JSON.stringify({ type: 'assistant', message: { content: [] } });
    const half = Math.floor(text.length / 2);
    const lines = joinPieces(
      [
        { seq: 1, stream: 'stdout', text: text.slice(0, half), continues: true },
        { seq: 2, stream: 'stdout', text: text.slice(half) },
      ],
      false,
    );
    expect(lines).toHaveLength(1);
    expect(lines[0]).toMatchObject({ seq: 1, text, tooLong: false });
    expect(lines[0]?.event).toEqual({ type: 'assistant', message: { content: [] } });
  });

  it('keeps the pieces of stdout and stderr apart when they alternate', () => {
    const lines = joinPieces(
      [
        { seq: 1, stream: 'stdout', text: 'out ', continues: true },
        { seq: 2, stream: 'stderr', text: 'err ', continues: true },
        { seq: 3, stream: 'stdout', text: 'end' },
        { seq: 4, stream: 'stderr', text: 'end' },
      ],
      false,
    );
    expect(lines.map((line) => [line.stderr, line.text])).toEqual([
      [false, 'out end'],
      [true, 'err end'],
    ]);
  });

  it('holds back a line still being written until the run is over', () => {
    const open = [{ seq: 4, stream: 'stdout' as const, text: 'half', continues: true }];
    expect(joinPieces(open, false)).toEqual([]);
    expect(joinPieces(open, true).map((line) => line.text)).toEqual(['half']);
  });

  it('names a line longer than the limit instead of keeping it', () => {
    const piece = 'x'.repeat(MAX_JOINED / 2 + 1);
    const lines = joinPieces(
      [
        { seq: 9, stream: 'stdout', text: piece, continues: true },
        { seq: 10, stream: 'stdout', text: piece },
      ],
      false,
    );
    expect(lines).toHaveLength(1);
    expect(lines[0]).toMatchObject({ seq: 9, text: null, tooLong: true });
  });

  it('keeps a later line back while an earlier one is open, and gives all once over', () => {
    const entries: LogEntry[] = [
      { seq: 1, stream: 'stdout', text: 'out ', continues: true },
      { seq: 2, stream: 'stderr', text: 'warn' },
    ];
    expect(joinPieces(entries, false)).toEqual([]);
    expect(joinPieces(entries, true).map((line) => [line.seq, line.text])).toEqual([
      [1, 'out '],
      [2, 'warn'],
    ]);
    const closed = [...entries, { seq: 3, stream: 'stdout' as const, text: 'end' }];
    expect(joinPieces(closed, false).map((line) => [line.seq, line.text])).toEqual([
      [1, 'out end'],
      [2, 'warn'],
    ]);
  });

  it('takes the event the daemon already parsed and leaves other lines as text', () => {
    const lines = joinPieces(
      [
        { seq: 1, stream: 'stdout', event: { type: 'result' } },
        { seq: 2, stream: 'stdout', text: 'plain words' },
        { seq: 3, stream: 'stdout', text: '{"broken' },
      ],
      false,
    );
    expect(lines.map((line) => line.event)).toEqual([{ type: 'result' }, undefined, undefined]);
    expect(lines.map((line) => line.text)).toEqual([null, 'plain words', '{"broken']);
  });
});

describe('buildTimeline', () => {
  it('shows what the program wrote that is no event as raw lines, errors from stderr', () => {
    const { items } = build(logText(1, 'booting'), logText(2, 'it broke', 'stderr'));
    expect(items).toMatchObject([
      { kind: 'raw', text: 'booting', stderr: false },
      { kind: 'raw', text: 'it broke', stderr: true },
    ]);
    expect(items.map(filterOf)).toEqual(['text', 'errors']);
  });

  it('shows the start of a run, and any other system event by its kind', () => {
    const { items } = build(
      logEvent(1, { type: 'system', subtype: 'init', model: 'claude-sonnet-5' }),
      logEvent(2, { type: 'system', subtype: 'compact' }),
    );
    expect(items).toMatchObject([
      { kind: 'start', model: 'claude-sonnet-5' },
      { kind: 'raw', text: 'system: compact' },
    ]);
  });

  it('shows text and thinking of the assistant, and skips a text of blanks', () => {
    const { items } = build(
      logEvent(
        1,
        assistantEvent([
          { type: 'thinking', thinking: 'weighing options' },
          textBlock('   '),
          textBlock('I will read the file'),
        ]),
      ),
    );
    expect(items).toMatchObject([
      { kind: 'thinking', text: 'weighing options' },
      { kind: 'say', text: 'I will read the file' },
    ]);
    expect(new Set(items.map((item) => item.key)).size).toBe(2);
  });

  it('matches a result to its call and keeps both on one step', () => {
    const { items } = build(
      logEvent(1, assistantEvent([toolUse('c1', 'Bash', { command: 'cargo test' })])),
      logEvent(2, toolResultEvent('c1', [{ type: 'text', text: 'ok 12 passed' }])),
    );
    expect(items).toHaveLength(1);
    expect(items[0]).toMatchObject({
      kind: 'tool',
      name: 'Bash',
      summary: 'cargo test',
      result: { text: 'ok 12 passed', isError: false },
    });
    expect(items.map(filterOf)).toEqual(['tools']);
  });

  it('marks a call with a failed result as an error', () => {
    const { items } = build(
      logEvent(1, assistantEvent([toolUse('c1', 'Bash', { command: 'false' })])),
      logEvent(2, toolResultEvent('c1', 'exit 1', true)),
    );
    expect(items[0]).toMatchObject({ result: { text: 'exit 1', isError: true } });
    expect(items.map(filterOf)).toEqual(['errors']);
  });

  it('leaves a call without a result open, and shows a result without its call', () => {
    const { items } = build(
      logEvent(1, assistantEvent([toolUse('c1', 'Read', { file_path: 'a.rs' })])),
      logEvent(2, toolResultEvent('gone', 'late words')),
    );
    expect(items).toMatchObject([
      { kind: 'tool', id: 'c1', result: null },
      { kind: 'tool', name: 'Result', result: { text: 'late words' } },
    ]);
  });

  it('reads edits of files as diffs and sorts them under edits', () => {
    const { items } = build(
      logEvent(
        1,
        assistantEvent([
          toolUse('e1', 'Edit', { file_path: 'a.ts', old_string: 'x', new_string: 'y' }),
          toolUse('w1', 'Write', { file_path: 'b.ts', content: 'z' }),
        ]),
      ),
    );
    expect(items.map((item) => (item.kind === 'tool' ? item.diffs.length : -1))).toEqual([1, 1]);
    expect(items.map(filterOf)).toEqual(['edits', 'edits']);
  });

  it('puts the tokens of a message on its first step only, however many events it comes in', () => {
    const usage = { input_tokens: 10, output_tokens: 4, cache_read_input_tokens: 2 };
    const message = (content: unknown[]) => ({
      type: 'assistant',
      message: { id: 'msg_1', content, usage },
    });
    const { items } = build(
      logEvent(1, message([textBlock('first')])),
      logEvent(2, message([toolUse('c1', 'Glob', { pattern: '*.rs' })])),
    );
    expect(items[0]?.usage).toEqual({ input: 10, output: 4, cacheRead: 2, cacheWrite: 0 });
    expect(items[1]?.usage).toBeNull();
  });

  it('shows the prompt a user gave, as text or as blocks', () => {
    const { items } = build(
      logEvent(1, { type: 'user', message: { content: 'Fix the login' } }),
      logEvent(2, {
        type: 'user',
        message: { content: [{ type: 'text', text: 'And the logout' }] },
      }),
    );
    expect(items).toMatchObject([
      { kind: 'prompt', text: 'Fix the login' },
      { kind: 'prompt', text: 'And the logout' },
    ]);
  });

  it('ends with the result of the run: facts when it went well, the reason when it did not', () => {
    const { items } = build(
      logEvent(1, {
        type: 'result',
        subtype: 'success',
        result: 'All done',
        num_turns: 3,
        duration_ms: 4500,
        total_cost_usd: 0.12,
      }),
      logEvent(2, { type: 'result', subtype: 'error_max_turns', is_error: true }),
    );
    expect(items).toMatchObject([
      { kind: 'done', ok: true, turns: 3, durationMs: 4500, costUsd: 0.12 },
      { kind: 'done', ok: false, text: 'error_max_turns', turns: null },
    ]);
    expect(items.map(filterOf)).toEqual(['text', 'errors']);
  });

  it('shows an event of an unknown type as its JSON', () => {
    const { items } = build(logEvent(1, { type: 'rate_limit_event', info: 1 }));
    expect(items).toMatchObject([{ kind: 'raw', text: '{"type":"rate_limit_event","info":1}' }]);
  });

  it('shows a line over the limit as one note, without its text', () => {
    const half = 'x'.repeat(MAX_JOINED / 2 + 1);
    const { items } = build(
      { seq: 1, stream: 'stdout', text: half, continues: true },
      { seq: 2, stream: 'stdout', text: half },
    );
    expect(items).toHaveLength(1);
    expect(items[0]).toMatchObject({ kind: 'raw' });
    expect(items[0]?.kind === 'raw' && items[0].text).toContain('is not shown');
  });

  it('keeps the steps of a sub-agent apart, under the label of its Task call', () => {
    const { agents, items } = build(
      logEvent(
        1,
        assistantEvent([toolUse('task1', 'Task', { description: 'Find the callers' })], 'a'),
      ),
      logEvent(2, assistantEvent([textBlock('searching')], 'b', { parent_tool_use_id: 'task1' })),
      logEvent(3, toolResultEvent('task1', 'found three')),
    );
    expect(agents).toEqual([
      { id: MAIN_AGENT, label: 'Main agent', parent: null },
      { id: 'task1', label: 'Find the callers', parent: MAIN_AGENT },
    ]);
    expect(items.map((item) => item.agent)).toEqual([MAIN_AGENT, 'task1']);
  });

  it('names a sub-agent whose Task call is not in the log', () => {
    const { agents } = build(
      logEvent(1, assistantEvent([textBlock('hi')], 'b', { parent_tool_use_id: 'lost' })),
    );
    expect(agents.map((agent) => agent.label)).toEqual(['Main agent', 'Sub-agent']);
  });

  it('takes the duration of a call from the times of the events, when they carry them', () => {
    const { items } = build(
      logEvent(
        1,
        assistantEvent([toolUse('c1', 'Bash', { command: 'sleep 2' })], 'm', {
          timestamp: '2026-01-01T10:00:00.000Z',
        }),
      ),
      logEvent(2, toolResultEvent('c1', '', false, { timestamp: '2026-01-01T10:00:02.500Z' })),
    );
    expect(items[0]).toMatchObject({
      at: Date.parse('2026-01-01T10:00:00.000Z'),
      durationMs: 2500,
    });
  });

  it('has no duration without times', () => {
    const { items } = build(
      logEvent(1, assistantEvent([toolUse('c1', 'Bash', { command: 'ls' })])),
      logEvent(2, toolResultEvent('c1', '')),
    );
    expect(items[0]).toMatchObject({ at: null, durationMs: null });
  });

  describe('durations from the time the runner read the lines', () => {
    const call = assistantEvent([toolUse('c1', 'Bash', { command: 'ls' })]);

    it('is the time between the call line and its result line', () => {
      const { items } = build(
        logEvent(1, call, 'stdout', 1000),
        logEvent(2, toolResultEvent('c1', ''), 'stdout', 3500),
      );
      expect(items[0]).toMatchObject({ at: 1000, durationMs: 2500 });
    });

    it('is none when the call line or the result line has no time', () => {
      const result = toolResultEvent('c1', '');
      const noCall = build(logEvent(1, call), logEvent(2, result, 'stdout', 3500));
      const noResult = build(logEvent(1, call, 'stdout', 1000), logEvent(2, result));
      expect(noCall.items[0]).toMatchObject({ at: null, durationMs: null });
      expect(noResult.items[0]).toMatchObject({ at: 1000, durationMs: null });
    });

    it('is overruled by the timestamp of the event', () => {
      const stamped = (stamp: string) => ({ timestamp: stamp });
      const { items } = build(
        logEvent(
          1,
          assistantEvent([toolUse('c1', 'Bash', {})], 'm', stamped('2026-01-01T10:00:00.000Z')),
          'stdout',
          5,
        ),
        logEvent(
          2,
          toolResultEvent('c1', '', false, stamped('2026-01-01T10:00:02.000Z')),
          'stdout',
          9,
        ),
      );
      expect(items[0]).toMatchObject({
        at: Date.parse('2026-01-01T10:00:00.000Z'),
        durationMs: 2000,
      });
    });

    it('takes the time of the last piece of a call line split in two', () => {
      const text = JSON.stringify(call);
      const half = Math.floor(text.length / 2);
      const { items } = build(
        { seq: 1, stream: 'stdout', text: text.slice(0, half), continues: true, at: 900 },
        { seq: 2, stream: 'stdout', text: text.slice(half), at: 1000 },
        logEvent(3, toolResultEvent('c1', ''), 'stdout', 1800),
      );
      expect(items[0]).toMatchObject({ at: 1000, durationMs: 800 });
    });

    it('is none for a result whose call is not in the log', () => {
      const { items } = build(logEvent(1, toolResultEvent('lost', 'x'), 'stdout', 3500));
      expect(items[0]).toMatchObject({ kind: 'tool', at: 3500, durationMs: null });
    });

    it('gives a sub-agent call the time up to its own result', () => {
      const { items } = build(
        logEvent(
          1,
          assistantEvent([toolUse('task1', 'Task', { description: 'Look' })]),
          'stdout',
          1000,
        ),
        logEvent(
          2,
          assistantEvent([textBlock('searching')], 'b', { parent_tool_use_id: 'task1' }),
          'stdout',
          2000,
        ),
        logEvent(3, toolResultEvent('task1', 'found'), 'stdout', 6000),
      );
      expect(items[0]).toMatchObject({ name: 'Task', durationMs: 5000 });
    });

    it('never goes below zero when the clock went back', () => {
      const { items } = build(
        logEvent(1, call, 'stdout', 3000),
        logEvent(2, toolResultEvent('c1', ''), 'stdout', 1000),
      );
      expect(items[0]).toMatchObject({ durationMs: 0 });
    });
  });

  it('is empty for an empty log', () => {
    expect(build()).toEqual({
      agents: [{ id: MAIN_AGENT, label: 'Main agent', parent: null }],
      items: [],
    });
  });
});

describe('toolSummary and toolLabel', () => {
  it('names what a call works on', () => {
    expect(toolSummary('Bash', { command: 'git status\ngit diff' })).toBe('git status');
    expect(toolSummary('Bash', { description: 'Show status', command: 'git status' })).toBe(
      'Show status',
    );
    expect(toolSummary('Read', { file_path: 'a/b.rs' })).toBe('a/b.rs');
    expect(toolSummary('Grep', { pattern: 'todo', path: 'src' })).toBe('todo in src');
    expect(toolSummary('Grep', { pattern: 'todo' })).toBe('todo');
    expect(toolSummary('Glob', { pattern: '**/*.ts' })).toBe('**/*.ts');
    expect(toolSummary('WebFetch', { url: 'https://example.test' })).toBe('https://example.test');
    expect(toolSummary('TodoWrite', { todos: [{}, {}] })).toBe('2 items');
    expect(toolSummary('Custom', { first: 'value', second: 'other' })).toBe('value');
    expect(toolSummary('Custom', null)).toBe('');
  });

  it('cuts a long first line', () => {
    const summary = toolSummary('Bash', { command: 'x'.repeat(400) });
    expect(summary.length).toBeLessThanOrEqual(140);
    expect(summary.endsWith('...')).toBe(true);
  });

  it('reads the server and tool of an MCP tool', () => {
    expect(toolLabel('mcp__github__create_issue')).toBe('github \u00b7 create_issue');
    expect(toolLabel('Bash')).toBe('Bash');
  });
});

// The log as the hook keeps it: one array that grows in place, and a count of what is in it.
function log() {
  const lines: LogEntry[] = [];
  const builder = new TimelineBuilder();
  return {
    add(...entries: LogEntry[]) {
      for (const entry of entries) lines.push(entry);
    },
    update(over = false) {
      return builder.update(lines, lines.length, over);
    },
  };
}

describe('TimelineBuilder', () => {
  it('gives the same timeline back while nothing new is in the log', () => {
    const run = log();
    run.add(logEvent(1, assistantEvent([textBlock('one')])));
    const first = run.update();
    expect(run.update()).toBe(first);
  });

  it('keeps the steps it already has when the log grows', () => {
    const run = log();
    run.add(
      logEvent(1, assistantEvent([textBlock('one')], 'm1')),
      logEvent(
        2,
        assistantEvent(
          [toolUse('c1', 'Edit', { file_path: 'a', old_string: 'x', new_string: 'y' })],
          'm2',
        ),
      ),
      logEvent(3, toolResultEvent('c1', 'done')),
    );
    const before = run.update();
    run.add(logEvent(4, assistantEvent([textBlock('two')], 'm3')));
    const after = run.update();
    expect(after).not.toBe(before);
    expect(after.items).toHaveLength(3);
    expect(after.items[0]).toBe(before.items[0]);
    expect(after.items[1]).toBe(before.items[1]);
    expect(before.items).toHaveLength(2);
  });

  it('computes the diff of an edit once, however long the log goes on', () => {
    const run = log();
    run.add(
      logEvent(1, assistantEvent([toolUse('w1', 'Write', { file_path: 'a', content: 'x' })])),
    );
    const diffs = run.update().items.map((item) => (item.kind === 'tool' ? item.diffs : null));
    for (let at = 2; at < 20; at += 1)
      run.add(logEvent(at, assistantEvent([textBlock(String(at))], `m${String(at)}`)));
    const later = run.update().items.map((item) => (item.kind === 'tool' ? item.diffs : null));
    expect(later[0]).toBe(diffs[0]);
  });

  it('replaces a call by a copy when its result comes, and no other step', () => {
    const run = log();
    run.add(
      logEvent(1, assistantEvent([textBlock('before')], 'm1')),
      logEvent(2, assistantEvent([toolUse('c1', 'Bash', { command: 'ls' })], 'm2')),
      logEvent(3, assistantEvent([textBlock('after')], 'm3')),
    );
    const before = run.update();
    run.add(logEvent(4, toolResultEvent('c1', 'files')));
    const after = run.update();
    expect(after.items[0]).toBe(before.items[0]);
    expect(after.items[2]).toBe(before.items[2]);
    expect(after.items[1]).not.toBe(before.items[1]);
    expect(before.items[1]).toMatchObject({ result: null });
    expect(after.items[1]).toMatchObject({ result: { text: 'files' } });
  });

  it('puts later tokens of a message on its first step by a copy, only when they differ', () => {
    const message = (content: unknown[], output: number) =>
      logEvent(1, {
        type: 'assistant',
        message: { id: 'msg', content, usage: { input_tokens: 5, output_tokens: output } },
      });
    const run = log();
    run.add(message([textBlock('first')], 4));
    const first = run.update();
    run.add(message([toolUse('c1', 'Glob', { pattern: '*' })], 4));
    const same = run.update();
    expect(same.items[0]).toBe(first.items[0]);
    run.add(message([toolUse('c2', 'Glob', { pattern: '*' })], 9));
    const grown = run.update();
    expect(grown.items[0]).not.toBe(first.items[0]);
    expect(grown.items[0]?.usage).toMatchObject({ output: 9 });
    expect(grown.items[1]).toBe(same.items[1]);
  });

  it('joins a line split over two pages of the log, and shows nothing of it before', () => {
    const text = JSON.stringify(assistantEvent([textBlock('a long thought')]));
    const half = Math.floor(text.length / 2);
    const run = log();
    run.add({ seq: 1, stream: 'stdout', text: text.slice(0, half), continues: true });
    expect(run.update().items).toEqual([]);
    run.add({ seq: 2, stream: 'stdout', text: text.slice(half) });
    expect(run.update().items).toMatchObject([{ kind: 'say', text: 'a long thought', key: '1.0' }]);
  });

  it('shows a line left open as it is once the run is over', () => {
    const run = log();
    run.add({ seq: 1, stream: 'stdout', text: 'cut off', continues: true });
    expect(run.update(false).items).toEqual([]);
    expect(run.update(true).items).toMatchObject([{ kind: 'raw', text: 'cut off' }]);
  });

  it('equals a fresh build of the same prefix after every entry', () => {
    const text = JSON.stringify(assistantEvent([textBlock('before')], 'm1'));
    const half = Math.floor(text.length / 2);
    const entries: LogEntry[] = [
      { seq: 1, stream: 'stdout', text: text.slice(0, half), continues: true },
      { seq: 2, stream: 'stderr', text: 'warn' },
      { seq: 3, stream: 'stdout', text: text.slice(half) },
      logEvent(4, assistantEvent([textBlock('after')], 'm4')),
    ];
    const run = log();
    entries.forEach((entry, at) => {
      run.add(entry);
      const prefix = entries.slice(0, at + 1);
      expect(run.update(false).items).toEqual(buildTimeline(prefix, false).items);
    });
    expect(run.update(true).items).toEqual(buildTimeline(entries, true).items);
  });

  it('shows a stderr row only after the line of stdout that was open before it', () => {
    const run = log();
    run.add({ seq: 1, stream: 'stdout', text: 'out ', continues: true });
    run.add({ seq: 2, stream: 'stderr', text: 'warn' });
    expect(run.update().items).toEqual([]);
    run.add({ seq: 3, stream: 'stdout', text: 'end' });
    expect(run.update().items.map((item) => [item.seq, item.kind === 'raw' && item.text])).toEqual([
      [1, 'out end'],
      [2, 'warn'],
    ]);
  });

  it('starts over when it is given another log', () => {
    const builder = new TimelineBuilder();
    const one = [logEvent(1, assistantEvent([textBlock('one')]))];
    const two = [logEvent(1, assistantEvent([textBlock('two')]))];
    expect(builder.update(one, 1, true).items).toMatchObject([{ text: 'one' }]);
    expect(builder.update(two, 1, true).items).toMatchObject([{ text: 'two' }]);
  });
});

const RUN = 'run-1';

function note(id: number, at: number, overrides: Partial<TeamMessageInput> = {}): TeamMessageInput {
  return {
    id: `m${String(id)}`,
    seq: id,
    authorKind: 'person',
    kind: 'chat',
    body: `note ${String(id)}`,
    createdAt: at,
    ...overrides,
  };
}

describe('withTeam', () => {
  const timed = () =>
    build(
      logEvent(1, assistantEvent([textBlock('first')]), 'stdout', 1000),
      logEvent(2, assistantEvent([textBlock('second')]), 'stdout', 2000),
    );

  it('places the messages among the steps by time', () => {
    const merged = withTeam(timed(), teamNotes([note(2, 2500), note(1, 1500), note(3, 500)], RUN));
    expect(merged.items.map((item) => (item.kind === 'say' ? item.text : item.kind))).toEqual([
      'team',
      'first',
      'team',
      'second',
      'team',
    ]);
    expect(merged.items.filter((item) => item.kind === 'team').map((item) => item.at)).toEqual([
      500, 1500, 2500,
    ]);
  });

  it('puts a message at the time of a step after the step', () => {
    const merged = withTeam(timed(), teamNotes([note(1, 1000)], RUN));
    expect(merged.items.map((item) => item.kind)).toEqual(['say', 'team', 'say']);
  });

  it('lets a step without a time keep the place of the one before it', () => {
    const run = build(
      logEvent(1, assistantEvent([textBlock('first')]), 'stdout', 1000),
      logText(2, 'no time'),
      logEvent(3, assistantEvent([textBlock('third')]), 'stdout', 3000),
    );
    const merged = withTeam(run, teamNotes([note(1, 1500)], RUN));
    expect(merged.items.map((item) => item.kind)).toEqual(['say', 'raw', 'team', 'say']);
  });

  it('keeps the steps as they are and gives the same timeline back with no messages', () => {
    const run = timed();
    expect(withTeam(run, [])).toBe(run);
    const merged = withTeam(run, teamNotes([note(1, 1500)], RUN));
    expect(merged.agents).toBe(run.agents);
    expect(merged.items.filter((item) => item.kind !== 'team')).toEqual(run.items);
  });

  it('names the author and the addressee of a message', () => {
    const merged = withTeam(
      build(),
      teamNotes(
        [
          note(1, 1, { authorKind: 'person' }),
          note(2, 2, { authorKind: 'system', toRole: 'builder' }),
          note(3, 3, { authorKind: 'member', role: 'reviewer', toRole: 'builder', toSlot: 1 }),
        ],
        RUN,
      ),
    );
    expect(merged.items).toMatchObject([
      { kind: 'team', key: 'team-m1', from: 'Person', to: 'everyone', own: false },
      { kind: 'team', from: 'Team', to: 'Builder' },
      { kind: 'team', from: 'Reviewer', to: 'Builder 2', note: 'chat' },
    ]);
  });

  it('marks the messages the run wrote itself', () => {
    const merged = withTeam(
      build(),
      teamNotes(
        [
          note(1, 1, { authorKind: 'member', role: 'builder', runId: RUN }),
          note(2, 2, { runId: 'x' }),
        ],
        RUN,
      ),
    );
    expect(merged.items.map((item) => item.kind === 'team' && item.own)).toEqual([true, false]);
  });

  it('counts the messages as text for the filters', () => {
    const [item] = withTeam(build(), teamNotes([note(1, 1)], RUN)).items;
    expect(item && filterOf(item)).toBe('text');
  });
});
