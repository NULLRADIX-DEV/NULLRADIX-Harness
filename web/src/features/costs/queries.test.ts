import { QueryClient } from '@tanstack/react-query';
import { describe, expect, it } from 'vitest';
import { liveRegistry } from '../../app/liveRegistry';
import { costKeys } from './queries';

const DAY = costKeys.report({ groupBy: 'day', ticketKey: null });
const TICKETS = costKeys.report({ groupBy: 'ticket', ticketKey: null });

// Which of the cached reports a change of the entity marks stale, as the stream does.
async function staleAfter(entity: string): Promise<string[]> {
  const client = new QueryClient();
  client.setQueryData(DAY, 1);
  client.setQueryData(TICKETS, 1);
  for (const queryKey of liveRegistry[entity] ?? []) {
    await client.invalidateQueries({ queryKey });
  }
  return [
    ...(client.getQueryState(DAY)?.isInvalidated === true ? ['day'] : []),
    ...(client.getQueryState(TICKETS)?.isInvalidated === true ? ['ticket'] : []),
  ];
}

describe('the costs live registry', () => {
  it.each(['run', 'account', 'project', 'budget'])(
    'refetches every report on a %s change',
    async (entity) => {
      expect(await staleAfter(entity)).toEqual(['day', 'ticket']);
    },
  );

  it.each(['ticket', 'question'])(
    'refetches only the by-ticket report on a %s change, which shows the titles',
    async (entity) => {
      expect(await staleAfter(entity)).toEqual(['ticket']);
    },
  );

  it('leaves the costs alone on a note change', async () => {
    expect(await staleAfter('note')).toEqual([]);
  });
});
