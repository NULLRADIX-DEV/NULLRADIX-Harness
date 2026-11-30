import { queryOptions, useIsMutating, useMutation } from '@tanstack/react-query';
import { useEffect, useRef, useSyncExternalStore } from 'react';
import { api, type components } from '../../shared/api/client';
import { unwrap } from '../../shared/api/errors';
import { useInvalidate } from '../../shared/query/useInvalidate';
import { dispatcherKeys } from './queries';

export type DispatcherStatus = components['schemas']['DispatcherStatusDto'];
export type DispatcherOverview = components['schemas']['DispatcherOverviewDto'];
export type DispatcherPhase = components['schemas']['DispatcherPhaseDto'];
export type PassReport = components['schemas']['PassReportDto'];

export const PAUSE_MINUTES = 60;

export function dispatcherStatusQuery() {
  return queryOptions({
    queryKey: dispatcherKeys.status(),
    queryFn: async () => unwrap(await api.GET('/api/v1/dispatcher')),
  });
}

// The state with what the overview shows; with a board, the readiness of its tickets only.
export function dispatcherOverviewQuery(boardId: string | null) {
  return queryOptions({
    queryKey: dispatcherKeys.overview(boardId),
    queryFn: async () =>
      unwrap(
        await api.GET('/api/v1/dispatcher/overview', {
          params: { query: boardId === null ? {} : { boardId } },
        }),
      ),
  });
}

export type DispatcherCommand = 'pause' | 'resume' | 'enable' | 'disable' | 'pass';

// One key for the commands of every view; each reads the state of the last one sent.
const COMMAND_KEY = [...dispatcherKeys.all, 'command'] as const;

async function sendCommand(command: DispatcherCommand) {
  switch (command) {
    case 'enable':
    case 'disable':
      return unwrap(
        await api.PATCH('/api/v1/dispatcher', { body: { enabled: command === 'enable' } }),
      );
    case 'pause':
      return unwrap(
        await api.POST('/api/v1/dispatcher/pause', { body: { minutes: PAUSE_MINUTES } }),
      );
    case 'resume':
      return unwrap(await api.POST('/api/v1/dispatcher/resume'));
    case 'pass':
      return unwrap(await api.POST('/api/v1/dispatcher/passes'));
  }
}

export interface CommandCallbacks {
  onSuccess?: () => void;
  onError?: (error: Error) => void;
}

// A failure of a command from a view closed meanwhile; the indicator reports it once.
let unseen: Error | null = null;
const unseenListeners = new Set<() => void>();

function setUnseen(error: Error | null): void {
  if (unseen === error) return;
  unseen = error;
  for (const listener of unseenListeners) listener();
}

function subscribeUnseen(listener: () => void): () => void {
  unseenListeners.add(listener);
  return () => {
    unseenListeners.delete(listener);
  };
}

// Tests call it between cases; the failure lives for the whole visit otherwise.
export function forgetUnseenCommandFailure(): void {
  setUnseen(null);
}

export function useUnseenCommandFailure(): Error | null {
  return useSyncExternalStore(subscribeUnseen, () => unseen);
}

// The dispatcher buttons of the indicator, the overview and the palette.
export function useDispatcherCommands() {
  const invalidate = useInvalidate(dispatcherKeys.status());
  const mounted = useRef(false);
  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
    };
  }, []);
  const mutation = useMutation({
    mutationKey: COMMAND_KEY,
    mutationFn: sendCommand,
    onError: (error) => {
      if (!mounted.current) setUnseen(error);
    },
    onSettled: invalidate,
  });
  const running = useIsMutating({ mutationKey: COMMAND_KEY });
  return {
    run: (command: DispatcherCommand, callbacks: CommandCallbacks = {}) => {
      setUnseen(null);
      mutation.mutate(command, callbacks);
    },
    // a command of any view is still on its way
    busy: running > 0,
    // only the failure of a command this view sent
    error: mutation.error,
  };
}
