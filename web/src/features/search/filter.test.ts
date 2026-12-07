import { describe, expect, it } from 'vitest';
import {
  NO_FILTER,
  dayStart,
  isFiltering,
  logScope,
  readFilter,
  scopeOf,
  writeFilter,
  type SearchFilter,
} from './filter';

const read = (query: string) => readFilter(new URLSearchParams(query));

describe('readFilter', () => {
  it('reads every part of the address', () => {
    expect(
      read(
        'q=login&kinds=note,ticket&project=ARC&board=b1&status=blocked,open&label=ui,db&since=7d',
      ),
    ).toEqual({
      q: 'login',
      kinds: ['ticket', 'note'],
      project: 'ARC',
      board: 'b1',
      status: ['blocked', 'open'],
      label: 'ui,db',
      since: '7d',
      from: '',
      to: '',
    });
  });

  it('reads nothing as no filter', () => {
    expect(read('')).toEqual(NO_FILTER);
  });

  it('drops values it does not know and treats every kind as none', () => {
    const filter = read(
      'kinds=ticket,question,note,run&status=bogus,done&since=1y&from=2026-13-40',
    );
    expect(filter.kinds).toEqual([]);
    expect(filter.status).toEqual(['done']);
    expect(filter.since).toBe('');
    expect(filter.from).toBe('');
  });

  it('reads a range of days', () => {
    expect(read('from=2026-12-01&to=2026-12-05')).toMatchObject({
      from: '2026-12-01',
      to: '2026-12-05',
    });
  });
});

describe('writeFilter', () => {
  it('writes what differs and leaves other parameters alone', () => {
    const filter: SearchFilter = {
      ...NO_FILTER,
      q: 'login',
      kinds: ['ticket'],
      status: ['done'],
      since: '24h',
    };
    const next = writeFilter(new URLSearchParams('other=1&q=old&status=open'), filter);
    expect(next.toString()).toBe('other=1&q=login&kinds=ticket&status=done&since=24h');
  });

  it('writes a range instead of a preset', () => {
    const next = writeFilter(new URLSearchParams(), {
      ...NO_FILTER,
      since: '7d',
      from: '2026-12-01',
    });
    expect(next.toString()).toBe('from=2026-12-01');
  });

  it('writes no kinds for all of them and no label for blank text', () => {
    const next = writeFilter(new URLSearchParams(), {
      ...NO_FILTER,
      kinds: ['ticket', 'question', 'note', 'run'],
      label: ' , ',
    });
    expect(next.toString()).toBe('');
  });

  it('round trips', () => {
    const filter: SearchFilter = {
      q: 'a b',
      kinds: ['question', 'run'],
      project: 'ARC',
      board: 'b1',
      status: ['open', 'failed'],
      label: 'ui, db',
      since: '',
      from: '2026-12-01',
      to: '2026-12-05',
    };
    expect(readFilter(writeFilter(new URLSearchParams(), filter))).toEqual(filter);
  });
});

describe('isFiltering', () => {
  it('ignores the words', () => {
    expect(isFiltering({ ...NO_FILTER, q: 'login' })).toBe(false);
    expect(isFiltering({ ...NO_FILTER, label: 'ui' })).toBe(true);
    expect(isFiltering({ ...NO_FILTER, to: '2026-12-05' })).toBe(true);
  });
});

describe('dayStart', () => {
  it('is local midnight, and shifts by whole days', () => {
    expect(dayStart('2026-12-01')).toBe(new Date(2026, 11, 1).getTime());
    expect(dayStart('2026-12-31', 1)).toBe(new Date(2027, 0, 1).getTime());
  });

  it('refuses text that is no day', () => {
    expect(dayStart('2026-02-30')).toBeNull();
    expect(dayStart('yesterday')).toBeNull();
  });
});

describe('scopeOf', () => {
  it('makes the last day of a range exclusive on the next midnight', () => {
    const scope = scopeOf({ ...NO_FILTER, from: '2026-12-01', to: '2026-12-05' }, 'p1');
    expect(scope.projectId).toBe('p1');
    expect(scope.from).toBe(new Date(2026, 11, 1).getTime());
    expect(scope.to).toBe(new Date(2026, 11, 6).getTime());
    expect(scope.since).toBe('');
  });

  it('lets a range win over a preset', () => {
    expect(scopeOf({ ...NO_FILTER, since: '7d', to: '2026-12-05' }, '').since).toBe('');
  });

  it('splits labels', () => {
    expect(scopeOf({ ...NO_FILTER, label: ' ui, db ,ui' }, '').label).toEqual(['ui', 'db']);
  });
});

describe('logScope', () => {
  it('keeps run statuses only', () => {
    const scope = scopeOf({ ...NO_FILTER, status: ['done', 'failed', 'open', 'lost'] }, '');
    expect(logScope(scope).status).toEqual(['failed', 'lost']);
  });
});
