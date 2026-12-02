import { useSyncExternalStore } from 'react';
import type { ConnectionState } from './connection';

let state: ConnectionState = 'connecting';
let retryHandler: (() => void) | null = null;
const listeners = new Set<() => void>();

export function setConnectionState(next: ConnectionState): void {
  if (next === state) return;
  state = next;
  listeners.forEach((listener) => {
    listener();
  });
}

export function setRetryHandler(handler: (() => void) | null): void {
  retryHandler = handler;
}

export function retryConnection(): void {
  retryHandler?.();
}

function subscribe(listener: () => void): () => void {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

export function useConnectionState(): ConnectionState {
  return useSyncExternalStore(subscribe, () => state);
}
