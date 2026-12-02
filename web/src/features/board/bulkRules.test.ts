import { describe, expect, it } from 'vitest';
import { cardOf, ticket } from '../../test/boardServer';
import { listKeys, moveOptions, partialMessage } from './bulkRules';

describe('bulk rules', () => {
  it('offers a status when any selected card can take it', () => {
    const free = cardOf(ticket({ number: 1 }));
    const held = cardOf(ticket({ number: 2, dependsOpen: ['ARC-0009'], waiting: true }));
    const open = (cards: Parameters<typeof moveOptions>[0], status: string) =>
      moveOptions(cards).find((option) => option.status === status)?.open;
    expect(open([held], 'in-progress')).toBe(false);
    expect(open([held], 'planned')).toBe(true);
    expect(open([held, free], 'in-progress')).toBe(true);
    expect(open([free], 'backlog')).toBe(false);
  });

  it('names failed and skipped tickets and cuts long lists', () => {
    expect(listKeys(['A-1', 'A-2', 'A-3', 'A-4', 'A-5'])).toBe('A-1, A-2, A-3 +2 more');
    expect(partialMessage('Moved', { ok: 3, failed: ['A-1'], skipped: ['A-2'] })).toBe(
      'Moved 3 of 5 - 1 failed: A-1; 1 skipped: A-2',
    );
  });
});
