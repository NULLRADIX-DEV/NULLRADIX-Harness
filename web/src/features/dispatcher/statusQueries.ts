import { queryOptions, useMutation, useMutationState } from '@tanstack/react-query';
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

// The dispatcher buttons of the indicator, the overview and the palette; a failure outlives its view.
export function useDispatcherCommands() {
  const invalidate = useInvalidate(dispatcherKeys.status());
  const mutation = useMutation({
    mutationKey: COMMAND_KEY,
    mutationFn: sendCommand,
    onSettled: invalidate,
  });
  const sent = useMutationState({
    filters: { mutationKey: COMMAND_KEY },
    select: (each) => each.state,
  });
  const last = sent.at(-1);
  return {
    run: (command: DispatcherCommand, callbacks: CommandCallbacks = {}) => {
      mutation.mutate(command, callbacks);
    },
    busy: sent.some((state) => state.status === 'pending'),
    error: last?.status === 'error' ? last.error : null,
  };
}
