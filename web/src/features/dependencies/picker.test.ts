import { describe, expect, it } from 'vitest';
import {
  CYCLE_REASON,
  canEditDependencies,
  matchesTicket,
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
      expect(matchesTicket(ticket, query), query).toBe(true);
    }
    for (const query of ['arc-8', 'web-7', '17', 'signup']) {
      expect(matchesTicket(ticket, query), query).toBe(false);
    }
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

  it('lets only open tickets change their dependencies', () => {
    expect(canEditDependencies({ status: 'in-progress' })).toBe(true);
    expect(canEditDependencies({ status: 'done' })).toBe(false);
    expect(canEditDependencies({ status: 'not-needed' })).toBe(false);
  });
});
