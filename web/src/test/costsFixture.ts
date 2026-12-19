import type { CostGroup, CostReport, CostTotals } from '../features/costs/queries';

export const NO_TOTALS: CostTotals = {
  runs: 0,
  costUsd: 0,
  inputTokens: 0,
  outputTokens: 0,
  cacheReadTokens: 0,
  cacheWriteTokens: 0,
  runsWithoutCost: 0,
};

export function group(key: string, label: string, overrides: Partial<CostGroup> = {}): CostGroup {
  return { key, label, ...NO_TOTALS, ...overrides };
}

export function report(overrides: Partial<CostReport> = {}): CostReport {
  return {
    from: '2026-12-01',
    to: '2026-12-08',
    groupBy: 'day',
    items: [],
    more: false,
    total: NO_TOTALS,
    ...overrides,
  };
}

export const TOTAL: CostTotals = {
  runs: 5,
  costUsd: 1.2345,
  inputTokens: 12_300,
  outputTokens: 4_100_000,
  cacheReadTokens: 950,
  cacheWriteTokens: 0,
  runsWithoutCost: 1,
};

const DAYS: CostGroup[] = [
  group('2026-12-06', '6 Dec', { runs: 1, costUsd: 0.4, inputTokens: 1000, outputTokens: 500 }),
  group('2026-12-07', '7 Dec', { runs: 4, costUsd: 0.8345, inputTokens: 11_300 }),
];

// The answers of the daemon for a month of work on two projects.
export function answer(groupBy: string): CostReport {
  switch (groupBy) {
    case 'project':
      return report({
        groupBy: 'project',
        total: TOTAL,
        items: [
          group('ARC', 'Arches', { runs: 4, costUsd: 1.1, runsWithoutCost: 1 }),
          group('none', 'No project', { runs: 1, costUsd: 0.1345 }),
        ],
      });
    case 'account':
      return report({
        groupBy: 'account',
        total: TOTAL,
        items: [group('a1', 'Main account', { runs: 5, costUsd: 1.2345 })],
      });
    case 'model':
      return report({
        groupBy: 'model',
        total: TOTAL,
        items: [group('fake-opus', 'fake-opus', { runs: 5, costUsd: 1.2345 })],
      });
    case 'ticket':
      return report({
        groupBy: 'ticket',
        total: TOTAL,
        more: true,
        items: [group('ARC-0001', 'Show the board', { runs: 2, costUsd: 0.9 })],
      });
    case 'team':
      return report({
        groupBy: 'team',
        total: TOTAL,
        more: true,
        items: [group('t1', 'ARC-0001', { runs: 3, costUsd: 0.9 })],
      });
    default:
      return report({ total: TOTAL, items: DAYS });
  }
}
