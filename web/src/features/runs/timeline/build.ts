import { fileDiffs } from './diff';
import { seatName, type ROLE_NAMES } from '../../teams/labels';
import { MAIN_AGENT, type Agent, type StepUsage, type Timeline, type TimelineItem } from './model';

// A line of the log as the daemon gives it, its event as a value where it is a whole object.
export interface LogEntry {
  seq: number;
  stream: 'stdout' | 'stderr';
  text?: string | null;
  event?: unknown;
  continues?: boolean;
  // Milliseconds since the epoch when the runner read the line; none in older runs.
  at?: number | null;
}

// Pieces of one line are joined up to this many characters; a longer line is named, not shown.
export const MAX_JOINED = 2_000_000;

interface Whole {
  seq: number;
  stderr: boolean;
  text: string | null;
  event: unknown;
  // The line was longer than `MAX_JOINED`.
  tooLong: boolean;
  // When its last piece was read.
  at: number | null;
}

interface Open {
  seq: number;
  parts: string[];
  size: number;
  tooLong: boolean;
  at: number | null;
}

function parseObject(text: string): unknown {
  if (!text.trimStart().startsWith('{')) return undefined;
  try {
    return JSON.parse(text) as unknown;
  } catch {
    return undefined;
  }
}

type Stream = LogEntry['stream'];

function finish(entry: Open, stderr: boolean): Whole {
  const text = entry.tooLong ? null : entry.parts.join('');
  return {
    seq: entry.seq,
    stderr,
    text,
    event: text === null ? undefined : parseObject(text),
    tooLong: entry.tooLong,
    at: entry.at,
  };
}

// Puts the pieces of long lines together, one line at a time as the pieces come.
class Joiner {
  private readonly open: Record<Stream, Open | undefined> = {
    stdout: undefined,
    stderr: undefined,
  };

  // The whole line this entry ends, if it ends one.
  add(entry: LogEntry): Whole | null {
    const stderr = entry.stream === 'stderr';
    const piece = entry.text ?? '';
    const started = this.open[entry.stream];
    if (!started && entry.continues !== true) {
      return {
        seq: entry.seq,
        stderr,
        text: entry.event === undefined || entry.event === null ? piece : null,
        event: entry.event ?? undefined,
        tooLong: false,
        at: entry.at ?? null,
      };
    }
    const current = started ?? { seq: entry.seq, parts: [], size: 0, tooLong: false, at: null };
    this.open[entry.stream] = current;
    current.at = entry.at ?? null;
    current.size += piece.length;
    if (current.size > MAX_JOINED) {
      current.tooLong = true;
      current.parts = [];
    } else if (!current.tooLong) {
      current.parts.push(piece);
    }
    if (entry.continues === true) return null;
    this.open[entry.stream] = undefined;
    return finish(current, stderr);
  }

  // The seq of the oldest line still being written, if there is one.
  oldestOpen(): number | null {
    const seqs = [this.open.stdout?.seq, this.open.stderr?.seq].filter((seq) => seq !== undefined);
    return seqs.length === 0 ? null : Math.min(...seqs);
  }

  // The lines still being written, as far as they got.
  rest(): Whole[] {
    const lines: Whole[] = [];
    for (const stream of ['stdout', 'stderr'] as const) {
      const open = this.open[stream];
      if (open) lines.push(finish(open, stream === 'stderr'));
      this.open[stream] = undefined;
    }
    return lines;
  }
}

function bySeq(left: Whole, right: Whole): number {
  return left.seq - right.seq;
}

// A line waits while an older one is open, so a feed page by page equals a fresh build.
class Sequencer {
  private readonly joiner = new Joiner();
  private waiting: Whole[] = [];

  // The lines that may go on now, by seq; all of them when the run is over.
  take(entries: readonly LogEntry[], over: boolean): Whole[] {
    for (const entry of entries) {
      const whole = this.joiner.add(entry);
      if (whole) this.waiting.push(whole);
    }
    if (over) this.waiting.push(...this.joiner.rest());
    const below = this.joiner.oldestOpen() ?? Number.POSITIVE_INFINITY;
    const ready: Whole[] = [];
    const kept: Whole[] = [];
    for (const line of this.waiting) (line.seq < below ? ready : kept).push(line);
    this.waiting = kept;
    return ready.sort(bySeq);
  }
}

// Whole lines out of the pieces; lines still being written wait, unless the run is over.
export function joinPieces(entries: readonly LogEntry[], over: boolean): Whole[] {
  return new Sequencer().take(entries, over);
}

type Fields = Record<string, unknown>;

function fields(value: unknown): Fields | null {
  return value !== null && typeof value === 'object' && !Array.isArray(value)
    ? (value as Fields)
    : null;
}

function str(value: unknown): string | null {
  return typeof value === 'string' ? value : null;
}

function num(value: unknown): number | null {
  return typeof value === 'number' && Number.isFinite(value) ? value : null;
}

function firstLine(text: string, max = 140): string {
  const line = text.split('\n').find((candidate) => candidate.trim() !== '') ?? '';
  const flat = line.trim().replaceAll(/\s+/g, ' ');
  return flat.length > max ? `${flat.slice(0, max - 3)}...` : flat;
}

// A short account of what a call does, from its input.
export function toolSummary(name: string, input: unknown): string {
  const own = fields(input) ?? {};
  const path = str(own['file_path']) ?? str(own['notebook_path']) ?? str(own['path']);
  switch (name) {
    case 'Bash':
    case 'PowerShell':
      return firstLine(str(own['description']) ?? str(own['command']) ?? '');
    case 'Read':
    case 'Edit':
    case 'MultiEdit':
    case 'Write':
    case 'NotebookEdit':
      return path ?? '';
    case 'Grep': {
      const pattern = str(own['pattern']) ?? '';
      return path ? `${pattern} in ${path}` : pattern;
    }
    case 'Glob':
      return str(own['pattern']) ?? '';
    case 'WebFetch':
      return str(own['url']) ?? '';
    case 'WebSearch':
      return str(own['query']) ?? '';
    case 'Task':
    case 'Agent':
      return str(own['description']) ?? str(own['subagent_type']) ?? '';
    case 'TodoWrite': {
      const todos = Array.isArray(own['todos']) ? own['todos'].length : 0;
      return `${String(todos)} items`;
    }
    default: {
      const first = Object.values(own).find((value): value is string => typeof value === 'string');
      return first === undefined ? '' : firstLine(first);
    }
  }
}

// The short name of a tool: `mcp__server__tool` reads `server . tool`.
export function toolLabel(name: string): string {
  const match = /^mcp__(.+?)__(.+)$/.exec(name);
  if (!match) return name;
  const [, server = '', tool = ''] = match;
  return `${server} \u00b7 ${tool}`;
}

function resultText(content: unknown): string {
  if (typeof content === 'string') return content;
  if (!Array.isArray(content)) return '';
  return content
    .map((block) => {
      const own = fields(block);
      if (own?.['type'] === 'image') return '[image]';
      return str(own?.['text']) ?? '';
    })
    .join('\n');
}

function stepUsage(message: Fields): StepUsage | null {
  const usage = fields(message['usage']);
  if (!usage) return null;
  return {
    input: num(usage['input_tokens']) ?? 0,
    output: num(usage['output_tokens']) ?? 0,
    cacheRead: num(usage['cache_read_input_tokens']) ?? 0,
    cacheWrite: num(usage['cache_creation_input_tokens']) ?? 0,
  };
}

function time(event: Fields): number | null {
  const stamp = str(event['timestamp']);
  if (stamp === null) return null;
  const millis = Date.parse(stamp);
  return Number.isNaN(millis) ? null : millis;
}

type ToolItem = Extract<TimelineItem, { kind: 'tool' }>;

function sameUsage(left: StepUsage | null, right: StepUsage): boolean {
  return (
    left !== null &&
    left.input === right.input &&
    left.output === right.output &&
    left.cacheRead === right.cacheRead &&
    left.cacheWrite === right.cacheWrite
  );
}

// A pushed step is not changed, a later event replaces it by a copy: the rest keeps identity.
class Builder {
  private readonly items: TimelineItem[] = [];
  private readonly agents = new Map<string, Agent>([
    [MAIN_AGENT, { id: MAIN_AGENT, label: 'Main agent', parent: null }],
  ]);
  // The place in `items` of the call with this id, and of the first step of a message.
  private readonly calls = new Map<string, number>();
  private readonly messages = new Map<string, number>();
  // The agents that Task calls name, before their first event arrives.
  private readonly spawned = new Map<string, { label: string; parent: string }>();

  add(line: Whole): void {
    const event = fields(line.event);
    if (line.tooLong) {
      this.raw(line, `A line of more than ${String(MAX_JOINED)} characters is not shown.`);
    } else if (event === null || str(event['type']) === null) {
      this.raw(line, line.text ?? JSON.stringify(line.event));
    } else {
      this.event(line, event);
    }
  }

  timeline(): Timeline {
    return { agents: [...this.agents.values()], items: [...this.items] };
  }

  private push(item: TimelineItem): void {
    this.items.push(item);
  }

  private base(line: Whole, event: Fields, agent: string, slot: number) {
    return {
      key: `${String(line.seq)}.${String(slot)}`,
      seq: line.seq,
      agent,
      at: time(event) ?? line.at,
      usage: null,
    };
  }

  private raw(line: Whole, text: string): void {
    this.push({
      key: `${String(line.seq)}.0`,
      seq: line.seq,
      agent: MAIN_AGENT,
      at: line.at,
      usage: null,
      kind: 'raw',
      text,
      stderr: line.stderr,
    });
  }

  private agentOf(event: Fields): string {
    const parent = str(event['parent_tool_use_id']);
    if (parent === null) return MAIN_AGENT;
    if (!this.agents.has(parent)) {
      const named = this.spawned.get(parent);
      this.agents.set(parent, {
        id: parent,
        label: named?.label ?? 'Sub-agent',
        parent: named?.parent ?? MAIN_AGENT,
      });
    }
    return parent;
  }

  private event(line: Whole, event: Fields): void {
    const agent = this.agentOf(event);
    const kind = str(event['type']);
    if (kind === 'system') {
      const model = str(event['model']);
      if (str(event['subtype']) === 'init' && model !== null) {
        this.push({ ...this.base(line, event, agent, 0), kind: 'start', model });
      } else {
        this.raw(line, `system: ${str(event['subtype']) ?? 'event'}`);
      }
    } else if (kind === 'assistant') {
      this.assistant(line, event, agent);
    } else if (kind === 'user') {
      this.user(line, event, agent);
    } else if (kind === 'result') {
      this.push({
        ...this.base(line, event, agent, 0),
        kind: 'done',
        ok: str(event['subtype']) === 'success' && event['is_error'] !== true,
        text: str(event['result']) ?? str(event['subtype']) ?? '',
        turns: num(event['num_turns']),
        durationMs: num(event['duration_ms']),
        costUsd: num(event['total_cost_usd']),
      });
    } else {
      this.raw(line, JSON.stringify(event));
    }
  }

  private assistant(line: Whole, event: Fields, agent: string): void {
    const message = fields(event['message']) ?? {};
    const blocks = Array.isArray(message['content']) ? (message['content'] as unknown[]) : [];
    const usage = stepUsage(message);
    const messageId = str(message['id']);
    let slot = 0;
    for (const raw of blocks) {
      const block = fields(raw);
      const type = str(block?.['type']);
      if (!block || type === null) continue;
      const base = this.base(line, event, agent, slot);
      let item: TimelineItem | null = null;
      if (type === 'text') {
        const text = str(block['text']) ?? '';
        if (text.trim() !== '') item = { ...base, kind: 'say', text };
      } else if (type === 'thinking') {
        const text = str(block['thinking']) ?? str(block['text']) ?? '';
        item = { ...base, kind: 'thinking', text };
      } else if (type === 'tool_use') {
        item = this.call(base, block, agent);
      }
      if (item === null) continue;
      slot += 1;
      // each content block arrives as its own event with the tokens of the message so far
      const first = messageId === null ? undefined : this.messages.get(messageId);
      if (messageId !== null && usage && first === undefined) {
        item = { ...item, usage };
        this.messages.set(messageId, this.items.length);
      }
      if (item.kind === 'tool') this.calls.set(item.id, this.items.length);
      this.push(item);
      if (usage && first !== undefined) this.recount(first, usage);
    }
  }

  private recount(at: number, usage: StepUsage): void {
    const step = this.items[at];
    if (step === undefined || sameUsage(step.usage, usage)) return;
    this.items[at] = { ...step, usage };
  }

  private call(base: ReturnType<Builder['base']>, block: Fields, agent: string): ToolItem {
    const name = str(block['name']) ?? '?';
    const id = str(block['id']) ?? base.key;
    const input = block['input'];
    const item: ToolItem = {
      ...base,
      kind: 'tool',
      id,
      name,
      summary: toolSummary(name, input),
      input,
      result: null,
      diffs: fileDiffs(name, input),
      durationMs: null,
    };
    if (name === 'Task' || name === 'Agent') {
      this.spawned.set(id, { label: item.summary || 'Sub-agent', parent: agent });
      const known = this.agents.get(id);
      if (known && item.summary) known.label = item.summary;
    }
    return item;
  }

  private user(line: Whole, event: Fields, agent: string): void {
    const message = fields(event['message']) ?? {};
    const content = message['content'];
    if (typeof content === 'string') {
      if (content.trim() !== '') {
        this.push({ ...this.base(line, event, agent, 0), kind: 'prompt', text: content });
      }
      return;
    }
    const blocks = Array.isArray(content) ? (content as unknown[]) : [];
    let slot = 0;
    for (const raw of blocks) {
      const block = fields(raw);
      if (!block) continue;
      const type = str(block['type']);
      if (type === 'tool_result') {
        this.settle(line, event, block, agent, slot);
        slot += 1;
      } else if (type === 'text' && (str(block['text']) ?? '').trim() !== '') {
        this.push({
          ...this.base(line, event, agent, slot),
          kind: 'prompt',
          text: str(block['text']) ?? '',
        });
        slot += 1;
      }
    }
  }

  private settle(line: Whole, event: Fields, block: Fields, agent: string, slot: number): void {
    const id = str(block['tool_use_id']);
    const result = {
      text: resultText(block['content']),
      isError: block['is_error'] === true,
    };
    const at = id === null ? undefined : this.calls.get(id);
    const call = at === undefined ? undefined : this.items[at];
    if (at !== undefined && call?.kind === 'tool') {
      const ended = time(event) ?? line.at;
      const durationMs =
        ended !== null && call.at !== null ? Math.max(0, ended - call.at) : call.durationMs;
      this.items[at] = { ...call, result, durationMs };
      return;
    }
    // a result whose call is not in the log, such as one cut off before it
    this.push({
      ...this.base(line, event, agent, slot),
      kind: 'tool',
      id: id ?? `result-${String(line.seq)}`,
      name: 'Result',
      summary: '',
      input: null,
      result,
      diffs: [],
      durationMs: null,
    });
  }
}

// The timeline of a run, taken up where it ended as the log grows; open lines wait for the end.
export class TimelineBuilder {
  private sequencer = new Sequencer();
  private builder = new Builder();
  private view: Timeline | null = null;
  private source: readonly LogEntry[] | null = null;
  private used = 0;

  // The timeline of the first `count` entries of `lines`; the same one while nothing is new.
  update(lines: readonly LogEntry[], count: number, over: boolean): Timeline {
    if (lines !== this.source || count < this.used) {
      this.sequencer = new Sequencer();
      this.builder = new Builder();
      this.view = null;
      this.source = lines;
      this.used = 0;
    }
    const wholes = this.sequencer.take(lines.slice(this.used, count), over);
    this.used = count;
    if (wholes.length === 0 && this.view) return this.view;
    for (const line of wholes) this.builder.add(line);
    this.view = this.builder.timeline();
    return this.view;
  }
}

// The timeline of a whole log at once.
export function buildTimeline(entries: readonly LogEntry[], over: boolean): Timeline {
  return new TimelineBuilder().update(entries, entries.length, over);
}

// A message of the team channel as the daemon gives it.
export interface TeamMessageInput {
  id: string;
  seq: number;
  authorKind: string;
  runId?: string | null | undefined;
  role?: keyof typeof ROLE_NAMES | null | undefined;
  toRole?: keyof typeof ROLE_NAMES | null | undefined;
  toSlot?: number | null | undefined;
  kind: string;
  body: string;
  createdAt: number;
}

function author(message: TeamMessageInput): string {
  if (message.authorKind === 'person') return 'Person';
  if (message.authorKind === 'system') return 'Team';
  return message.role ? seatName(message.role) : 'Member';
}

function addressee(message: TeamMessageInput): string {
  return message.toRole ? seatName(message.toRole, message.toSlot) : 'everyone';
}

type TeamItem = Extract<TimelineItem, { kind: 'team' }>;

function teamItem(message: TeamMessageInput, runId: string): TeamItem {
  return {
    key: `team-${message.id}`,
    seq: message.seq,
    agent: MAIN_AGENT,
    at: message.createdAt,
    usage: null,
    kind: 'team',
    from: author(message),
    to: addressee(message),
    text: message.body,
    own: message.runId === runId,
    note: message.kind,
  };
}

// The messages of the channel as timeline items, oldest first.
export function teamNotes(messages: readonly TeamMessageInput[], runId: string): TeamItem[] {
  return messages
    .map((message) => teamItem(message, runId))
    .sort((left, right) => (left.at ?? 0) - (right.at ?? 0) || left.seq - right.seq);
}

// The timeline with the notes placed by time; the same one with none.
export function withTeam(timeline: Timeline, notes: readonly TeamItem[]): Timeline {
  if (notes.length === 0) return timeline;
  const items: TimelineItem[] = [];
  let next = 0;
  // a step without a time takes the one before it
  let known = Number.NEGATIVE_INFINITY;
  for (const item of timeline.items) {
    known = item.at ?? known;
    while (next < notes.length && (notes[next]?.at ?? 0) < known) {
      const note = notes[next];
      if (note) items.push(note);
      next += 1;
    }
    items.push(item);
  }
  items.push(...notes.slice(next));
  return { agents: timeline.agents, items };
}
