import type { FileDiff } from './diff';

// What the filters of the timeline pick by.
export type FilterKind = 'text' | 'tools' | 'edits' | 'errors';

export const FILTERS: readonly { kind: FilterKind; label: string }[] = [
  { kind: 'text', label: 'Text' },
  { kind: 'tools', label: 'Tools' },
  { kind: 'edits', label: 'Edits' },
  { kind: 'errors', label: 'Errors' },
];

export interface StepUsage {
  input: number;
  output: number;
  cacheRead: number;
  cacheWrite: number;
}

export interface ToolResult {
  text: string;
  isError: boolean;
}

interface Base {
  // Unique in the timeline; the first output line it came from, and its place in that line.
  key: string;
  seq: number;
  // The agent it belongs to, see `Agent`.
  agent: string;
  // Milliseconds since the epoch: the event's time, else when the runner read the line.
  at: number | null;
  // Tokens of the message the step belongs to; on the first step of a message only.
  usage: StepUsage | null;
}

export type TimelineItem = Base &
  (
    | { kind: 'start'; model: string }
    | { kind: 'prompt'; text: string }
    | { kind: 'say'; text: string }
    | { kind: 'thinking'; text: string }
    | {
        kind: 'tool';
        id: string;
        name: string;
        summary: string;
        input: unknown;
        result: ToolResult | null;
        diffs: FileDiff[];
        durationMs: number | null;
      }
    | {
        kind: 'done';
        ok: boolean;
        text: string;
        turns: number | null;
        durationMs: number | null;
        costUsd: number | null;
      }
    // A line that is no event: what the program wrote on its own.
    | { kind: 'raw'; text: string; stderr: boolean }
    // A message of the team channel the run wrote or got; `seq` is the message number.
    | {
        kind: 'team';
        from: string;
        to: string;
        text: string;
        // The run wrote it itself.
        own: boolean;
        // `chat`, `status` and so on.
        note: string;
      }
  );

// One agent of the run: the main one, or one a Task call started.
export interface Agent {
  id: string;
  label: string;
  // The agent whose Task call started this one; null for the main agent.
  parent: string | null;
}

export interface Timeline {
  agents: Agent[];
  items: TimelineItem[];
}

export const MAIN_AGENT = 'main';

export function filterOf(item: TimelineItem): FilterKind {
  switch (item.kind) {
    case 'tool':
      if (item.result?.isError) return 'errors';
      return item.diffs.length > 0 ? 'edits' : 'tools';
    case 'done':
      return item.ok ? 'text' : 'errors';
    case 'raw':
      return item.stderr ? 'errors' : 'text';
    default:
      return 'text';
  }
}
