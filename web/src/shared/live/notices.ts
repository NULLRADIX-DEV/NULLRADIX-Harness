import type { components } from '../api/schema';

export type NoticeEvent = components['schemas']['NoticeEventDto'];

// The server sends no more than these; a longer text is not ours.
export const TITLE_MAX = 100;
export const BODY_MAX = 200;
export const TAG_MAX = 64;
export const PATH_MAX = 200;

const KINDS: readonly string[] = [
  'merged',
  'blocked',
  'question',
  'paused',
  'review',
  'stuck',
  'merge-waiting',
  'session-waiting',
  'sessions-waiting',
  'session-ready',
  'question-new',
  'research',
  'budget-warning',
  'budget-reached',
];

// Characters as the server counts them: code points, not UTF-16 units.
function length(value: string): number {
  return Array.from(value).length;
}

function text(record: Record<string, unknown>, name: string, max: number): string | null {
  const value = record[name];
  return typeof value === 'string' && length(value) <= max ? value : null;
}

export function parseNotice(data: unknown): NoticeEvent | null {
  if (typeof data !== 'string') return null;
  let value: unknown;
  try {
    value = JSON.parse(data);
  } catch {
    return null;
  }
  if (typeof value !== 'object' || value === null) return null;
  const record = value as Record<string, unknown>;
  const kind = record['kind'];
  const title = text(record, 'title', TITLE_MAX);
  const body = text(record, 'body', BODY_MAX);
  const tag = text(record, 'tag', TAG_MAX);
  const path = text(record, 'path', PATH_MAX);
  if (typeof kind !== 'string' || !KINDS.includes(kind)) return null;
  if (title === null || body === null || tag === null || path === null) return null;
  if (typeof record['urgent'] !== 'boolean') return null;
  return { kind: kind as NoticeEvent['kind'], title, body, tag, path, urgent: record['urgent'] };
}

// A path of this app: one slash, never `//` or `/\` after it, no control characters.
export function isAppPath(path: string): boolean {
  return length(path) <= PATH_MAX && /^\/(?![/\\])\P{Cc}*$/u.test(path);
}

type Listener = (notice: NoticeEvent) => void;

const listeners = new Set<Listener>();

export function publishNotice(notice: NoticeEvent): void {
  listeners.forEach((listener) => {
    listener(notice);
  });
}

export function onNotice(listener: Listener): () => void {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}
