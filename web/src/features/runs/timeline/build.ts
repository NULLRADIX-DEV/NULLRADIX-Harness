import { fileDiffs } from './diff';
import { MAIN_AGENT, type Agent, type StepUsage, type Timeline, type TimelineItem } from './model';

// A line of the log as the daemon gives it, its event as a value where it is a whole object.
export interface LogEntry {
  seq: number;
  stream: 'stdout' | 'stderr';
  text?: string | null;
  event?: unknown;
  continues?: boolean;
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
}

interface Open {
  seq: number;
  parts: string[];
  size: number;
  tooLong: boolean;
}

function parseObject(text: string): unknown {
  if (!text.trimStart().startsWith('{')) return undefined;
  try {
    return JSON.parse(text) as unknown;
  } catch {
    return undefined;
  }
}

// Whole lines out of the pieces; lines still being written wait, unless the run is over.
export function joinPieces(entries: readonly LogEntry[], over: boolean): Whole[] {
  const lines: Whole[] = [];
  const open: Record<'stdout' | 'stderr', Open | undefined> = {
    stdout: undefined,
    stderr: undefined,
  };
  const finish = (entry: Open, stderr: boolean) => {
    const text = entry.tooLong ? null : entry.parts.join('');
    lines.push({
      seq: entry.seq,
      stderr,
      text,
      event: text === null ? undefined : parseObject(text),
      tooLong: entry.tooLong,
    });
  };
  for (const entry of entries) {
    const stderr = entry.stream === 'stderr';
    const piece = entry.text ?? '';
    const started = open[entry.stream];
    if (!started && entry.continues !== true) {
      lines.push({
        seq: entry.seq,
        stderr,
        text: entry.event === undefined || entry.event === null ? piece : null,
        event: entry.event ?? undefined,
        tooLong: false,
      });
      continue;
    }
    const current = started ?? { seq: entry.seq, parts: [], size: 0, tooLong: false };
    open[entry.stream] = current;
    current.size += piece.length;
    if (current.size > MAX_JOINED) {
      current.tooLong = true;
      current.parts = [];
    } else if (!current.tooLong) {
      current.parts.push(piece);
    }
    if (entry.continues !== true) {
      finish(current, stderr);
      open[entry.stream] = undefined;
    }
  }
  if (over) {
    for (const stream of ['stdout', 'stderr'] as const) {
      const rest = open[stream];
      if (rest) finish(rest, stream === 'stderr');
    }
  }
  return lines.sort((left, right) => left.seq - right.seq);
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

class Builder {
  readonly items: TimelineItem[] = [];
  private readonly agents = new Map<string, Agent>([
    [MAIN_AGENT, { id: MAIN_AGENT, label: 'Main agent', parent: null }],
  ]);
  private readonly calls = new Map<string, ToolItem>();
  private readonly messages = new Map<string, TimelineItem>();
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
    return { agents: [...this.agents.values()], items: this.items };
  }

  private push(item: TimelineItem): void {
    this.items.push(item);
  }

  private base(line: Whole, event: Fields, agent: string, slot: number) {
    return {
      key: `${String(line.seq)}.${String(slot)}`,
      seq: line.seq,
      agent,
      at: time(event),
      usage: null,
    };
  }

  private raw(line: Whole, text: string): void {
    this.push({
      key: `${String(line.seq)}.0`,
      seq: line.seq,
      agent: MAIN_AGENT,
      at: null,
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
      this.push(item);
      // each content block arrives as its own event with the tokens of the message so far
      if (messageId !== null && usage) {
        const first = this.messages.get(messageId);
        if (first) first.usage = usage;
        else {
          item.usage = usage;
          this.messages.set(messageId, item);
        }
      }
    }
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
    this.calls.set(id, item);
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
    const call = id === null ? undefined : this.calls.get(id);
    if (call) {
      call.result = result;
      const ended = time(event);
      if (ended !== null && call.at !== null) call.durationMs = Math.max(0, ended - call.at);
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

// The timeline of a run from its log; lines of the log still being written are left out.
export function buildTimeline(entries: readonly LogEntry[], over: boolean): Timeline {
  const builder = new Builder();
  for (const line of joinPieces(entries, over)) builder.add(line);
  return builder.timeline();
}
