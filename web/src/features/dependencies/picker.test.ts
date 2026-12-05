import { describe, expect, it } from 'vitest';
import { SEARCH_MAX } from '../graph/view';
import {
  CYCLE_REASON,
  TYPED_REASON,
  canEditDependencies,
  matchesTicket,
  parseQuery,
  pickerGroups,
  type PickerTicket,
} from './picker';

function candidate(number: number, overrides: Partial<PickerTicket> = {}): PickerTicket {
  return {
    key: `ARC-${String(number).padStart(4, '0')}`,
    title: `Ticket ${String(number)}`,
    status: 'backlog',
    column: 'backlog',
    ...overrides,
  };
}

const SELF = { key: 'ARC-0001', dependsOn: ['ARC-0002'] };

describe('matchesTicket', () => {
  const ticket = { key: 'ARC-0007', title: 'Login form' };

  it('finds a key with any case and padding, a part of it, or the title', () => {
    for (const query of ['', ' ', 'ARC-0007', 'arc-7', '7', '0007', 'arc-000', 'LOGIN', 'form']) {
      expect(matchesTicket(ticket, parseQuery(query)), query).toBe(true);
    }
    for (const query of ['arc-8', 'web-7', '17', 'signup']) {
      expect(matchesTicket(ticket, parseQuery(query)), query).toBe(false);
    }
  });
});

describe('parseQuery', () => {
  it('reads a key in linear time and cuts long searches', () => {
    expect(parseQuery(' ARC-0007 ')).toEqual({ text: 'arc-0007', project: 'arc', number: 7 });
    expect(parseQuery('7')).toEqual({ text: '7', project: null, number: 7 });
    expect(parseQuery('login')).toEqual({ text: 'login', project: null, number: null });
    const long = parseQuery(`x${'0'.repeat(50_000)}`);
    expect(long.text).toHaveLength(SEARCH_MAX);
    expect(long.number).toBeNull();
  });
});

describe('pickerGroups', () => {
  it('offers open board tickets but the ticket and its listed ones, by column', () => {
    const result = pickerGroups(
      SELF,
      [
        candidate(1),
        candidate(2),
        candidate(3, { status: 'planned', column: 'planned' }),
        candidate(4, { status: 'done', column: 'done' }),
        candidate(5, { status: 'not-needed', column: 'not-needed' }),
        candidate(6, { status: 'backlog', column: 'waiting' }),
        candidate(7),
      ],
      new Set(),
      '',
    );
    expect(result.groups.map((group) => [group.title, group.entries.map((e) => e.key)])).toEqual([
      ['Backlog', ['ARC-0007']],
      ['Waiting', ['ARC-0006']],
      ['Planned', ['ARC-0003']],
    ]);
    expect(result.more).toBe(0);
  });

  it('locks tickets depending on this one and names why', () => {
    const result = pickerGroups(SELF, [candidate(3), candidate(4)], new Set(['ARC-0004']), '');
    expect(result.groups[0]?.entries).toEqual([
      { key: 'ARC-0003', title: 'Ticket 3', disabled: false, reason: null },
      { key: 'ARC-0004', title: 'Ticket 4', disabled: true, reason: CYCLE_REASON },
    ]);
  });

  it('filters by the search and shows at most the limit', () => {
    const many = Array.from({ length: 30 }, (_, index) => candidate(index + 10));
    expect(pickerGroups(SELF, many, new Set(), 'arc-12').groups[0]?.entries).toHaveLength(1);
    const limited = pickerGroups(SELF, many, new Set(), 'ticket', 25);
    expect(limited.groups[0]?.entries).toHaveLength(25);
    expect(limited.more).toBe(5);
  });

  it('offers a full key not on the list, as for another board or a finished ticket', () => {
    const board = [candidate(3), candidate(4, { status: 'done', column: 'done' })];
    const typed = (query: string, dependents = new Set<string>()) =>
      pickerGroups(SELF, board, dependents, query).typed;
    expect(typed('web-12')).toEqual({
      key: 'WEB-0012',
      title: TYPED_REASON,
      disabled: false,
      reason: null,
    });
    expect(typed('arc-4')?.key).toBe('ARC-0004');
    for (const query of ['arc-3', 'arc-1', 'arc-2', '12', 'web']) {
      expect(typed(query), query).toBeNull();
    }
    expect(typed('arc-9', new Set(['ARC-0009']))).toBeNull();
  });

  it('lets only open tickets change their dependencies', () => {
    expect(canEditDependencies({ status: 'in-progress' })).toBe(true);
    expect(canEditDependencies({ status: 'done' })).toBe(false);
    expect(canEditDependencies({ status: 'not-needed' })).toBe(false);
  });
});
