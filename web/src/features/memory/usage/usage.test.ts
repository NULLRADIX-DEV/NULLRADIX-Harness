import { describe, expect, it } from 'vitest';
import { summary } from '../../../test/memoryServer';
import type { MemoryUsage } from './queries';
import { gapScopeLabel, sortByUse, usageBadge, usageText } from './usage';

const DAY = Date.UTC(2026, 11, 12, 12);

function use(entryId: string, count: number, lastUsedAt: number): [string, MemoryUsage] {
  return [entryId, { entryId, count, lastUsedAt }];
}

function ids(items: { id: string }[]): string[] {
  return items.map((item) => item.id);
}

describe('the sort by use', () => {
  const items = [
    summary({ id: 'busy', updatedAt: 10 }),
    summary({ id: 'stale', updatedAt: 20 }),
    summary({ id: 'never-new', updatedAt: 90 }),
    summary({ id: 'never-old', updatedAt: 30 }),
    summary({ id: 'rare', updatedAt: 40 }),
  ];
  const usage = new Map([use('busy', 9, DAY), use('stale', 5, DAY - 5000), use('rare', 1, DAY)]);

  it('puts entries never used first, the oldest change first, then the longest unused', () => {
    expect(ids(sortByUse(items, usage, 'unused'))).toEqual([
      'never-old',
      'never-new',
      'stale',
      'rare',
      'busy',
    ]);
  });

  it('puts the least used first whatever the time, never used before once used', () => {
    expect(ids(sortByUse(items, usage, 'least'))).toEqual([
      'never-old',
      'never-new',
      'rare',
      'stale',
      'busy',
    ]);
  });

  it('breaks a full tie by id and leaves its input alone', () => {
    const same = [summary({ id: 'b' }), summary({ id: 'a' })];
    expect(ids(sortByUse(same, new Map(), 'unused'))).toEqual(['a', 'b']);
    expect(ids(same)).toEqual(['b', 'a']);
  });
});

describe('the words about use', () => {
  it('says unused or the count with the last day', () => {
    expect(usageText(undefined)).toBe('Unused');
    expect(usageBadge(undefined)).toBe('Unused');
    expect(usageText({ entryId: 'a', count: 1, lastUsedAt: DAY })).toMatch(/^1 use, last /);
    expect(usageText({ entryId: 'a', count: 12, lastUsedAt: DAY })).toMatch(/^12 uses, last /);
    expect(usageBadge({ entryId: 'a', count: 12, lastUsedAt: DAY })).toMatch(/^12\u00d7 \u00b7 /);
  });

  it('names the scope of a gap', () => {
    const names = { project: (id: string) => `P-${id}`, board: (id: string) => `B-${id}` };
    expect(gapScopeLabel('any', names)).toBe('All areas');
    expect(gapScopeLabel('global', names)).toBe('General');
    expect(gapScopeLabel('project:7', names)).toBe('P-7');
    expect(gapScopeLabel('board:3', names)).toBe('Board B-3');
    expect(gapScopeLabel('applies:global', names)).toBe('General only');
    expect(gapScopeLabel('applies:project:7', names)).toBe('General, P-7');
    expect(gapScopeLabel('applies:board:3', names)).toBe('General, board B-3');
    expect(gapScopeLabel('applies:project:7/board:3', names)).toBe('General, P-7 and board B-3');
  });
});
