import { QueryClient } from '@tanstack/react-query';
import { describe, expect, it } from 'vitest';
import { liveRegistry } from '../../app/liveRegistry';
import { costKeys } from './queries';

async function staleAfter(entity: string): Promise<boolean> {
  const client = new QueryClient();
  const key = costKeys.report({ groupBy: 'day', ticketKey: null });
  client.setQueryData(key, 1);
  for (const queryKey of liveRegistry[entity] ?? []) {
    await client.invalidateQueries({ queryKey });
  }
  return client.getQueryState(key)?.isInvalidated === true;
}

describe('the costs live registry', () => {
  it.each(['run', 'account', 'project', 'budget'])(
    'refetches the costs on a %s change',
    async (entity) => {
      expect(await staleAfter(entity)).toBe(true);
    },
  );

  it('leaves the costs alone on a ticket change', async () => {
    expect(await staleAfter('ticket')).toBe(false);
  });
});
