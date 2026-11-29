import { QueryClient, type QueryKey } from '@tanstack/react-query';
import { describe, expect, it } from 'vitest';
import { liveRegistry } from '../../app/liveRegistry';
import { dispatcherKeys } from './queries';

// Which of the given cached queries a change of the entity marks stale, as the stream does.
async function staleAfter(entity: string, keys: Record<string, QueryKey>): Promise<string[]> {
  const client = new QueryClient();
  for (const key of Object.values(keys)) client.setQueryData(key, 1);
  for (const queryKey of liveRegistry[entity] ?? []) {
    await client.invalidateQueries({ queryKey });
  }
  return Object.entries(keys)
    .filter(([, key]) => client.getQueryState(key)?.isInvalidated === true)
    .map(([name]) => name);
}

const cached = {
  indicator: dispatcherKeys.status(),
  overview: dispatcherKeys.overview(null),
  boardOverview: dispatcherKeys.overview('board-1'),
  log: [...dispatcherKeys.log(), { level: 'info' }],
  suggestions: dispatcherKeys.suggestions(),
};

describe('the dispatcher live registry', () => {
  it('refreshes the configuration when its change entry or an account changes', () => {
    expect(liveRegistry['dispatcher-config']).toContainEqual(dispatcherKeys.all);
    expect(liveRegistry['account']).toContainEqual(dispatcherKeys.all);
  });

  it('refreshes the dashboard statistics when runs or the state change', () => {
    for (const entity of ['run', 'dispatcher-state']) {
      expect(liveRegistry[entity]).toContainEqual(dispatcherKeys.stats());
    }
  });

  it('refreshes the status and the overviews on a ticket change, not the log', async () => {
    expect(await staleAfter('ticket', cached)).toEqual(['indicator', 'overview', 'boardOverview']);
  });

  it('refreshes only the overviews on a worktree change, not the indicator', async () => {
    expect(await staleAfter('worktree', cached)).toEqual(['overview', 'boardOverview']);
  });

  it('refreshes the suggestions on a run or a setting change', async () => {
    expect(await staleAfter('run', cached)).toContain('suggestions');
    expect(await staleAfter('setting', cached)).toEqual(['suggestions']);
  });
});
