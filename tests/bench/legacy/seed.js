import { randomUUID } from 'node:crypto';
import { appendFileSync, mkdirSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { DatabaseSync } from 'node:sqlite';
import { random } from './lib.js';

// Share of tickets per status; a board in use has many finished tickets.
const MIX = [
  ['backlog', 25],
  ['planned', 20],
  ['in-progress', 8],
  ['blocked', 5],
  ['done', 42],
];
const PRIORITIES = ['low', 'normal', 'normal', 'high', 'urgent'];
const LABELS = ['backend', 'ui', 'docs', 'perf', 'infra', 'bug', 'auth', 'migration'];
const VERBS = [
  'Add',
  'Fix',
  'Refactor',
  'Document',
  'Speed up',
  'Port',
  'Remove',
  'Test',
  'Review',
  'Split',
];
const NOUNS = [
  'ticket list',
  'board columns',
  'run supervisor',
  'login flow',
  'theme loader',
  'event stream',
  'settings page',
  'merge queue',
  'usage meter',
  'inbox',
];
const SENTENCES = [
  'The current behaviour is hard to follow and gets in the way of the people using the board every day.',
  'Keep the change small and cover it with a test next to the code it touches.',
  'The result has to work on Windows, macOS and Linux without a new setting.',
  'Check the log of the last run before starting, the cause is usually named there.',
  'Anything that reads files must keep working when the folder holds several thousand entries.',
  'Do not change the public names, other tools depend on them.',
  'Write the reason for the change into the commit message in one short sentence.',
  'The dispatcher picks the ticket up as soon as its dependencies are done.',
];
const TOOLS = ['Read', 'Edit', 'Grep', 'Bash', 'Glob', 'Write'];
const FILES = [
  'src/board.rs',
  'src/tickets.rs',
  'web/src/App.tsx',
  'crates/api/src/runs.rs',
  'docs/plan.md',
  'tests/e2e/board.spec.ts',
];

export const SIZES = [300, 1000, 2000];
export const RUNS_PER_TICKET = 3;
export const BIG_LOG_LINES = 12_000;

function pick(rng, list) {
  return list[Math.floor(rng() * list.length)];
}

function paragraph(rng, count) {
  return Array.from({ length: count }, () => pick(rng, SENTENCES)).join(' ');
}

function statusFor(index) {
  let at = index % 100;
  for (const [status, share] of MIX) {
    if (at < share) return status;
    at -= share;
  }
  return 'backlog';
}

// The same ticket for both apps: `index` starts at 1.
export function ticketSpec(index, finished) {
  const rng = random(index * 7919);
  const status = statusFor(index * 37);
  const labels = Array.from({ length: Math.floor(rng() * 3) }, () => pick(rng, LABELS));
  return {
    title: `${pick(rng, VERBS)} ${pick(rng, NOUNS)} (${String(index)})`,
    description: paragraph(rng, 3 + Math.floor(rng() * 3)),
    acceptance: `${pick(rng, SENTENCES)} ${pick(rng, SENTENCES)}`,
    status,
    priority: pick(rng, PRIORITIES),
    labels: [...new Set(labels)],
    steps: ['Read the code', 'Make the change', 'Run the checks'],
    plan: status === 'backlog' ? undefined : paragraph(rng, 8),
    handbook: status === 'backlog' ? undefined : paragraph(rng, 4),
    comments: index % 4 === 0 ? [paragraph(rng, 2), paragraph(rng, 1)] : [],
    dependsOn: index % 10 === 0 ? finished : undefined,
  };
}

// Creates the main board with `count` tickets and a small side board, all through the HTTP API.
export async function seedBoards(app, count, log) {
  const project = await app.createProject('BEN', 'Bench');
  const main = await app.createBoard(project, 'Main');
  const side = await app.createBoard(project, 'Side');
  for (let n = 1; n <= 20; n += 1) {
    await app.createTicket(side, {
      ...ticketSpec(n),
      title: `Side ticket ${String(n)}`,
      plan: undefined,
      comments: [],
      dependsOn: undefined,
    });
  }
  const tickets = [];
  for (let n = 1; n <= count; n += 1) {
    const spec = ticketSpec(n, tickets.findLast((ticket) => ticket.status === 'done')?.key);
    const created = await app.createTicket(main, spec);
    if (spec.plan !== undefined) await app.writePlan(created, spec.plan, spec.handbook);
    for (const text of spec.comments) await app.comment(created, text);
    tickets.push({ key: created.key, status: spec.status });
    if (n % 250 === 0) log(`  ${String(n)}/${String(count)} tickets`);
  }
  return { main, side, tickets };
}

// Events of a Claude session: alternating calls and results, now and then a remark.
export function sessionEvents(count, seed) {
  const rng = random(seed);
  const events = [];
  let call = 0;
  while (events.length < count) {
    if (rng() < 0.12) {
      events.push({
        type: 'assistant',
        message: {
          id: `m${String(events.length)}`,
          content: [{ type: 'text', text: paragraph(rng, 1) }],
        },
      });
      continue;
    }
    call += 1;
    const id = `toolu_${String(call).padStart(6, '0')}`;
    const name = pick(rng, TOOLS);
    const file = pick(rng, FILES);
    const input =
      name === 'Bash'
        ? { command: `cargo test -p nullradix-api ${file}` }
        : name === 'Grep'
          ? { pattern: 'fn main', path: file }
          : { file_path: file };
    events.push({
      type: 'assistant',
      message: {
        id: `m${String(events.length)}`,
        content: [{ type: 'tool_use', id, name, input }],
      },
    });
    const output = Array.from(
      { length: 2 + Math.floor(rng() * 6) },
      () => `${file}:${String(Math.floor(rng() * 900))}: ${pick(rng, SENTENCES).slice(0, 70)}`,
    ).join('\n');
    events.push({
      type: 'user',
      message: { content: [{ type: 'tool_result', tool_use_id: id, content: output }] },
    });
  }
  return events.slice(0, count);
}

function describe(event) {
  const part = event.message.content[0];
  if (part.type === 'text') return `Claude: ${part.text.slice(0, 90)}`;
  if (part.type === 'tool_use')
    return `${part.name} ${part.input.file_path ?? part.input.path ?? part.input.command}`;
  return `result ${part.content.split('\n')[0].slice(0, 80)}`;
}

const PROMPT = Array.from(
  { length: 12 },
  (_, i) => `${String(i + 1)}. ${SENTENCES[i % SENTENCES.length]}`,
).join('\n');

function clock(base, offset) {
  const at = new Date(base + offset * 1000);
  return at.toTimeString().slice(0, 8);
}

function stamp(at) {
  const pad = (value) => String(value).padStart(2, '0');
  return `${String(at.getFullYear())}${pad(at.getMonth() + 1)}${pad(at.getDate())}-${pad(at.getHours())}${pad(at.getMinutes())}${pad(at.getSeconds())}`;
}

const START = Date.UTC(2026, 10, 1, 8, 0, 0);

// One run of a ticket: when it started, what it was, and whether it failed.
function runPlan(ticket, number, which) {
  const merge = which === RUNS_PER_TICKET - 1;
  const startedAt = START + (number * RUNS_PER_TICKET + which) * 60_000 * 7;
  return {
    kind: merge ? 'merge' : 'work',
    startedAt,
    endedAt: startedAt + 180_000 + ((number * 31 + which * 17) % 400) * 1000,
    failed: which === 1 && number % 5 === 0,
    ticket,
  };
}

// Legacy keeps a log file per run and a row of facts per recorded run.
export function seedLegacyRuns(home, tickets, lines, projectId, boardId, bigRun) {
  const dir = join(home, 'dispatch-logs');
  mkdirSync(dir, { recursive: true });
  const db = new DatabaseSync(join(home, 'board.db'));
  const insert = db.prepare(
    `INSERT INTO DispatchRuns (Id, Kind, SubjectId, ProjectId, BoardId, Agent, Attempt, Profile, Model, Effort, StartedAt, EndedAt, DurationMs, NumTurns, ExitCode, TimedOut, Outcome, AbortCategory, AbortReason, CostUsd, InputTokens, OutputTokens, CacheReadTokens, CacheWriteTokens, Source) ` +
      `VALUES (?, ?, ?, ?, ?, 'claude', ?, 'standard', 'claude-sonnet-5-5', 'high', ?, ?, ?, ?, ?, 0, ?, ?, ?, ?, ?, ?, ?, ?, 'dispatcher')`,
  );
  db.exec('BEGIN');
  tickets.forEach((ticket, index) => {
    for (let which = 0; which < RUNS_PER_TICKET; which += 1) {
      const run = runPlan(ticket, index, which);
      const startedAt = new Date(run.startedAt);
      const name = `${ticket.key}-${stamp(startedAt)}${run.kind === 'merge' ? '-merge' : ''}`;
      const events = sessionEvents(lines, index * 13 + which);
      const body = events
        .map((event, n) => `${clock(run.startedAt, n)}  ${describe(event)}`)
        .join('\n');
      writeFileSync(
        join(dir, `${name}.log`),
        `[dispatch] Start ${ticket.key} (${run.kind})\n[dispatch] Profile: standard\n[dispatch] Arbeitsanweisung:\n${PROMPT}\n[dispatch] Ausgabe:\n${body}\n[dispatch] Ende\n`,
      );
      insert.run(
        name,
        run.kind,
        ticket.key,
        projectId,
        boardId,
        which + 1,
        startedAt.toISOString(),
        new Date(run.endedAt).toISOString(),
        run.endedAt - run.startedAt,
        20 + (index % 30),
        run.failed ? 1 : 0,
        run.failed ? 'abort' : 'done',
        run.failed ? 'exit-code' : null,
        run.failed ? 'Claude exited with an error.' : null,
        0.4 + (index % 9) / 10,
        12_000 + index,
        3000 + which,
        90_000,
        4000,
      );
    }
  });
  db.exec('COMMIT');
  db.close();
  return writeLegacyBigRun(home, dir, tickets[0].key, bigRun);
}

function writeLegacyBigRun(home, dir, key, lines) {
  const startedAt = Date.UTC(2026, 10, 20, 9, 0, 0);
  const name = `${key}-${stamp(new Date(startedAt))}`;
  const events = sessionEvents(lines, 99);
  const body = events.map((event, n) => `${clock(startedAt, n)}  ${describe(event)}`).join('\n');
  writeFileSync(
    join(dir, `${name}.log`),
    `[dispatch] Start ${key} (work)\n[dispatch] Arbeitsanweisung:\n${PROMPT}\n[dispatch] Ausgabe:\n${body}\n[dispatch] Ende\n`,
  );
  // the transcript is the Claude Code session file named in session.json beside the log
  const cwd = 'C:/work/bench';
  const session = 'bench-session-1';
  const files = join(dir, `${name}.files`);
  mkdirSync(files, { recursive: true });
  writeFileSync(join(files, 'session.json'), JSON.stringify({ sessionId: session, cwd }));
  const folder = join(home, 'cc', 'projects', cwd.replaceAll(/[^A-Za-z0-9]/g, '-'));
  mkdirSync(folder, { recursive: true });
  const lines2 = events.map((event, n) =>
    JSON.stringify({
      type: event.type,
      uuid: `u${String(n)}`,
      timestamp: new Date(startedAt + n * 1000).toISOString(),
      cwd,
      isSidechain: false,
      message:
        event.type === 'assistant'
          ? event.message
          : { role: 'user', content: event.message.content },
    }),
  );
  writeFileSync(join(folder, `${session}.jsonl`), `${lines2.join('\n')}\n`);
  return { name: `${name}.log` };
}

function uuidBytes(id) {
  return Buffer.from(id.replaceAll('-', ''), 'hex');
}

// Main keeps a row per run and a folder per run with the output as indexed JSON lines.
export function seedMainRuns(home, tickets, lines, bigRun) {
  const root = join(home, 'data', 'runs');
  mkdirSync(root, { recursive: true });
  const db = new DatabaseSync(join(home, 'data', 'nullradix.db'));
  const insert = db.prepare(
    `INSERT INTO runs (id, label, status, exit_code, created_at, started_at, finished_at, version, kind, triggered_by, subject_key, profile_name, model, effort, max_turns, timeout_minutes, cwd, command_args, prompt, claude_session_id, outcome, num_turns, cost_usd, input_tokens, output_tokens, cache_read_tokens, cache_write_tokens, denied_count, agent) ` +
      `VALUES (?, ?, ?, ?, ?, ?, ?, 3, ?, 'dispatcher', ?, 'standard', 'claude-sonnet-5-5', 'high', 60, 60, 'C:/work/bench', '["-p","--output-format","stream-json"]', ?, ?, ?, ?, ?, ?, ?, ?, ?, 0, 'claude')`,
  );
  const write = (id, events, failed) => {
    const dir = join(root, id);
    mkdirSync(dir, { recursive: true });
    const output = [];
    const index = Buffer.alloc(events.length * 8);
    let offset = 0;
    events.forEach((event, n) => {
      const line = `${JSON.stringify({ seq: n + 1, stream: 'stdout', text: JSON.stringify(event) })}\n`;
      index.writeBigUInt64LE(BigInt(offset), n * 8);
      offset += Buffer.byteLength(line);
      output.push(line);
    });
    writeFileSync(join(dir, 'output.jsonl'), output.join(''));
    writeFileSync(join(dir, 'output.idx'), index);
    writeFileSync(
      join(dir, 'spec.json'),
      JSON.stringify({
        program: 'claude',
        args: [],
        cwd: 'C:/work/bench',
        timeoutMs: null,
        env: {},
        stdin: null,
        claude: true,
      }),
    );
    writeFileSync(
      join(dir, 'result.json'),
      JSON.stringify({
        outcome: failed ? 'failed' : 'succeeded',
        exitCode: failed ? 1 : 0,
        error: null,
      }),
    );
  };
  db.exec('BEGIN');
  tickets.forEach((ticket, index) => {
    for (let which = 0; which < RUNS_PER_TICKET; which += 1) {
      const run = runPlan(ticket, index, which);
      const id = randomUUID();
      write(id, sessionEvents(lines, index * 13 + which), run.failed);
      insert.run(
        uuidBytes(id),
        `${run.kind} ${ticket.key}`,
        run.failed ? 'failed' : 'succeeded',
        run.failed ? 1 : 0,
        run.startedAt,
        run.startedAt,
        run.endedAt,
        run.kind,
        ticket.key,
        PROMPT,
        randomUUID(),
        run.failed ? 'abort' : 'done',
        20 + (index % 30),
        0.4 + (index % 9) / 10,
        12_000 + index,
        3000 + which,
        90_000,
        4000,
      );
    }
  });
  const id = randomUUID();
  const startedAt = Date.UTC(2026, 10, 20, 9, 0, 0);
  write(id, sessionEvents(bigRun, 99), false);
  insert.run(
    uuidBytes(id),
    `work ${tickets[0].key}`,
    'succeeded',
    0,
    startedAt,
    startedAt,
    startedAt + 3_600_000,
    'work',
    tickets[0].key,
    PROMPT,
    randomUUID(),
    'done',
    400,
    9.5,
    900_000,
    90_000,
    5_000_000,
    90_000,
  );
  db.exec('COMMIT');
  db.close();
  return { id };
}

export function note(file, text) {
  appendFileSync(file, `${text}\n`);
}
