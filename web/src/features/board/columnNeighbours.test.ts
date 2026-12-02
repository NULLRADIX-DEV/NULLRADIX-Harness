import { describe, expect, it } from 'vitest';
import { filterCards, NO_FILTER } from './boardFilter';
import { columnNeighbours } from './columnNeighbours';

const CARDS = [
  { key: 'A-1', column: 'backlog' as const },
  { key: 'A-2', column: 'in-progress' as const },
  { key: 'A-3', column: 'backlog' as const },
  { key: 'A-4', column: 'backlog' as const },
];

describe('columnNeighbours', () => {
  it('stays inside the column of the ticket', () => {
    expect(columnNeighbours(CARDS, 'A-3')).toEqual({ previous: 'A-1', next: 'A-4' });
    expect(columnNeighbours(CARDS, 'A-1')).toEqual({ previous: null, next: 'A-3' });
    expect(columnNeighbours(CARDS, 'A-2')).toEqual({ previous: null, next: null });
  });

  it('has none for an unknown ticket or before the cards load', () => {
    expect(columnNeighbours(CARDS, 'A-9')).toEqual({ previous: null, next: null });
    expect(columnNeighbours(undefined, 'A-1')).toEqual({ previous: null, next: null });
  });

  it('skips tickets a filter hides', () => {
    const cards = CARDS.map((card) => ({
      ...card,
      title: card.key === 'A-3' ? 'Other' : 'Match',
      labels: [] as string[],
      priority: 'normal' as const,
      assignee: null,
    }));
    const shown = filterCards(cards, { ...NO_FILTER, q: 'match' });
    expect(columnNeighbours(shown, 'A-1')).toEqual({ previous: null, next: 'A-4' });
  });
});
