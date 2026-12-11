import type { QueryClient } from '@tanstack/react-query';
import type { components } from '../api/schema';
import { KEY_QUERY, readTabKey } from '../api/tabKey';
import { parseNotice, type NoticeEvent } from './notices';
import type { ChangeRegistry } from './registry';

export type Change = components['schemas']['ChangeDto'];

export const EVENTS_PATH = '/api/v1/events';
export const RECONNECT_BASE_MS = 1_000;
export const RECONNECT_MAX_MS = 30_000;

export const OFFLINE_AFTER_FAILURES = 4;

export type ConnectionState = 'connecting' | 'live' | 'reconnecting' | 'offline';

export function reconnectDelay(attempt: number): number {
  return Math.min(RECONNECT_BASE_MS * 2 ** attempt, RECONNECT_MAX_MS);
}

export function parseChange(data: unknown): Change | null {
  if (typeof data !== 'string') return null;
  let value: unknown;
  try {
    value = JSON.parse(data);
  } catch {
    return null;
  }
  if (typeof value !== 'object' || value === null) return null;
  const record = value as Record<string, unknown>;
  if (typeof record['seq'] !== 'number' || typeof record['entity'] !== 'string') return null;
  return value as Change;
}

export interface ChangeStreamOptions {
  queryClient: QueryClient;
  registry: ChangeRegistry;
  path?: string;
  onError?: () => void;
  onState?: (state: ConnectionState) => void;
  onNotice?: (notice: NoticeEvent) => void;
}

export class ChangeStreamConnection {
  private readonly options: ChangeStreamOptions;
  private source: EventSource | null = null;
  private timer: ReturnType<typeof setTimeout> | undefined;
  private attempt = 0;
  private lastSeq: number | null = null;
  private active = false;
  private current: ConnectionState = 'connecting';

  constructor(options: ChangeStreamOptions) {
    this.options = options;
  }

  get state(): ConnectionState {
    return this.current;
  }

  open(): void {
    if (this.active) return;
    this.active = true;
    this.setState('connecting');
    this.connect();
  }

  // Skips the wait and connects now, e.g. from the offline banner.
  retry(): void {
    if (!this.active) return;
    clearTimeout(this.timer);
    this.timer = undefined;
    this.source?.close();
    this.source = null;
    this.attempt = 0;
    this.setState('reconnecting');
    this.connect();
  }

  close(): void {
    this.active = false;
    clearTimeout(this.timer);
    this.timer = undefined;
    this.source?.close();
    this.source = null;
  }

  private setState(state: ConnectionState): void {
    if (state === this.current) return;
    this.current = state;
    this.options.onState?.(state);
  }

  private connect(): void {
    const path = this.options.path ?? EVENTS_PATH;
    // A new EventSource sends no headers, hence position and key in the query.
    const query = new URLSearchParams();
    if (this.lastSeq !== null) query.set('since', String(this.lastSeq));
    const key = readTabKey();
    if (key !== null) query.set(KEY_QUERY, key);
    const text = query.toString();
    const source = new EventSource(text === '' ? path : `${path}?${text}`);
    this.source = source;
    source.addEventListener('open', () => {
      this.attempt = 0;
      this.setState('live');
    });
    source.addEventListener('ready', (event) => {
      this.track(event);
      this.invalidateAll();
    });
    source.addEventListener('reset', (event) => {
      this.track(event);
      this.invalidateAll();
    });
    source.addEventListener('change', (event) => {
      const change = parseChange(event.data);
      if (!change) return;
      this.lastSeq = change.seq;
      this.invalidateEntity(change.entity);
    });
    source.addEventListener('notice', (event) => {
      // a notice has no id and never moves the position a reconnect resumes from
      const notice = parseNotice(event.data);
      if (notice) this.options.onNotice?.(notice);
    });
    source.addEventListener('error', () => {
      if (this.source !== source) return;
      source.close();
      this.source = null;
      this.options.onError?.();
      this.setState(this.attempt + 1 >= OFFLINE_AFTER_FAILURES ? 'offline' : 'reconnecting');
      this.scheduleReconnect();
    });
  }

  private scheduleReconnect(): void {
    if (!this.active) return;
    const delay = reconnectDelay(this.attempt);
    this.attempt += 1;
    this.timer = setTimeout(() => {
      this.timer = undefined;
      if (this.active) this.connect();
    }, delay);
  }

  private track(event: MessageEvent): void {
    const seq = Number.parseInt(event.lastEventId, 10);
    if (Number.isSafeInteger(seq)) this.lastSeq = seq;
  }

  private invalidateAll(): void {
    void this.options.queryClient.invalidateQueries();
  }

  private invalidateEntity(entity: string): void {
    const keys = this.options.registry[entity];
    if (!keys) {
      if (import.meta.env.DEV)
        console.warn(`change stream: no query keys registered for ${entity}`);
      return;
    }
    for (const queryKey of keys) {
      void this.options.queryClient.invalidateQueries({ queryKey });
    }
  }
}
