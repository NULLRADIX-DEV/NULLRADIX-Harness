import { describe, expect, it } from 'vitest';
import {
  choicesOf,
  filterCards,
  isFiltering,
  NO_FILTER,
  readFilter,
  writeFilter,
  type BoardFilter,
} from './boardFilter';

function card(key: string, title: string, extra: object = {}) {
  return {
    key,
    title,
    labels: [] as string[],
    priority: 'normal' as const,
    assignee: null,
    ...extra,
  };
}

const CARDS = [
  card('ARC-0001', 'Fix login', { labels: ['auth'], priority: 'urgent', assignee: 'Ben' }),
  card('ARC-0002', 'Write docs', { labels: ['docs'], assignee: 'Ana' }),
  card('ARC-0042', 'Tidy board', { labels: ['ui', 'auth'], priority: 'low' }),
];

function keys(filter: Partial<BoardFilter>): string[] {
  return filterCards(CARDS, { ...NO_FILTER, ...filter }).map((c) => c.key);
}

describe('filterCards', () => {
  it('keeps every card without a filter', () => {
    expect(isFiltering(NO_FILTER)).toBe(false);
    expect(keys({})).toEqual(['ARC-0001', 'ARC-0002', 'ARC-0042']);
    expect(keys({ q: '   ' })).toHaveLength(3);
  });

  it('matches the text against key, title and labels without case', () => {
    expect(keys({ q: 'arc-0042' })).toEqual(['ARC-0042']);
    expect(keys({ q: 'LOGIN' })).toEqual(['ARC-0001']);
    expect(keys({ q: 'docs' })).toEqual(['ARC-0002']);
    expect(keys({ q: 'au' })).toEqual(['ARC-0001', 'ARC-0042']);
    expect(keys({ q: 'nothing' })).toEqual([]);
  });

  it('takes any of several values of one part and all parts together', () => {
    expect(keys({ labels: ['docs', 'ui'] })).toEqual(['ARC-0002', 'ARC-0042']);
    expect(keys({ priorities: ['urgent', 'low'] })).toEqual(['ARC-0001', 'ARC-0042']);
    expect(keys({ assignees: ['ana', 'Ben'] })).toEqual(['ARC-0001', 'ARC-0002']);
    expect(keys({ labels: ['auth'], priorities: ['low'] })).toEqual(['ARC-0042']);
    expect(keys({ labels: ['auth'], q: 'fix' })).toEqual(['ARC-0001']);
  });
});

describe('filter in the address', () => {
  it('round-trips repeated values and keeps other params', () => {
    const filter: BoardFilter = {
      q: 'login',
      labels: ['auth', 'ui'],
      priorities: ['high'],
      assignees: ['Ben'],
    };
    const written = writeFilter(new URLSearchParams('ticket=ARC-0001&label=old'), filter);
    expect(written.get('ticket')).toBe('ARC-0001');
    expect(written.getAll('label')).toEqual(['auth', 'ui']);
    expect(readFilter(new URLSearchParams(written.toString()))).toEqual(filter);
  });

  it('drops empty parts and unknown priorities', () => {
    expect(writeFilter(new URLSearchParams('q=x'), NO_FILTER).toString()).toBe('');
    const read = readFilter(new URLSearchParams('priority=high&priority=bogus&label=&label=a'));
    expect(read.priorities).toEqual(['high']);
    expect(read.labels).toEqual(['a']);
  });
});

describe('choicesOf', () => {
  it('lists the labels and assignees once, sorted', () => {
    expect(choicesOf(CARDS)).toEqual({ labels: ['auth', 'docs', 'ui'], assignees: ['Ana', 'Ben'] });
  });
});
