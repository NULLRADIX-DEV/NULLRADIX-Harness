import type { RunDetail } from '../features/runs/dispatchQueries';
import type { LogEntry } from '../features/runs/timeline/build';
import type { Session } from '../features/sessions/queries';
import type { Run } from '../features/runs/queries';

export const WORK_ID = '0190a0b0-0000-7000-8000-0000000000d1';
export const MERGE_ID = '0190a0b0-0000-7000-8000-0000000000d2';
export const SHOT_ID = '0190a0b0-0000-7000-8000-0000000000e1';

export function dispatchRun(overrides: Partial<Run> = {}): Run {
  return {
    id: WORK_ID,
    label: 'ARC-0001 work',
    status: 'succeeded',
    createdAt: 1_000,
    startedAt: 1_000,
    finishedAt: 126_000,
    version: 3,
    dispatch: {
      kind: 'work',
      trigger: 'dispatcher',
      subjectKey: 'ARC-0001',
      configHash: 'abc',
      profile: {
        id: null,
        name: 'standard',
        agent: 'claude',
        fallbackFrom: null,
        model: 'claude-sonnet-5',
        effort: 'high',
        maxTurns: 40,
        timeoutMinutes: 30,
      },
    },
    result: {
      deniedCount: 2,
      usage: {
        costUsd: 0.43,
        inputTokens: 12_400,
        outputTokens: 3_100,
        cacheReadTokens: 80_000,
        cacheWriteTokens: 900,
        numTurns: 12,
        model: 'claude-sonnet-5',
        models: [],
      },
    },
    ...overrides,
  };
}

export function runDetail(overrides: Partial<RunDetail> = {}): RunDetail {
  return {
    ...dispatchRun(),
    args: [],
    prompt: 'Fix the login of ARC-0001',
    deniedTools: [{ tool: 'Bash', count: 2 }],
    screenshots: [{ id: SHOT_ID, mediaType: 'image/png', bytes: 10, createdAt: 2_000 }],
    ...overrides,
  };
}

// A line of the log whose text is a stream-json event, as the daemon gives it with its value.
export function logEvent(
  seq: number,
  event: unknown,
  stream: LogEntry['stream'] = 'stdout',
  at?: number,
) {
  return { seq, stream, event, ...(at === undefined ? {} : { at }) };
}

// A line of the log that is no event.
export function logText(
  seq: number,
  text: string,
  stream: LogEntry['stream'] = 'stdout',
  at?: number,
) {
  return { seq, stream, text, ...(at === undefined ? {} : { at }) };
}

export function logPage(lines: readonly unknown[], finished = true) {
  const last = lines.at(-1) as { seq: number } | undefined;
  return { lines, lastSeq: last?.seq ?? 0, finished, more: false };
}

export const assistantEvent = (blocks: unknown[], id = 'm1', extra: object = {}) => ({
  type: 'assistant',
  message: { id, content: blocks },
  ...extra,
});

export const textBlock = (text: string) => ({ type: 'text', text });

export const toolUse = (id: string, name: string, input: unknown) => ({
  type: 'tool_use',
  id,
  name,
  input,
});

export const toolResultEvent = (id: string, content: unknown, isError = false, extra = {}) => ({
  type: 'user',
  message: { content: [{ type: 'tool_result', tool_use_id: id, content, is_error: isError }] },
  ...extra,
});

export function activeSession(overrides: Partial<Session> = {}): Session {
  return {
    id: '0190a0b0-aaaa-7000-8000-000000000001',
    label: 'ARC-0001: Login',
    title: 'Login',
    cwd: '/work/arches',
    state: 'running',
    displayState: 'running',
    listening: true,
    startedAt: 5_000,
    lastEventAt: 6_000,
    endedAt: null,
    runtimeMs: 1_000,
    client: 'claude-code',
    subagents: [],
    tickets: [{ key: 'ARC-0001', title: 'Login page', status: 'in-progress' }],
    version: 1,
    ...overrides,
  };
}
