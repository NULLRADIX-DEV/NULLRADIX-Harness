import { addDays, isoDay } from '../dashboard/format';
import type { CostGroupBy, CostsParams } from './queries';

export type CostsPeriod = 'month' | 'today' | 'last30' | 'custom' | 'all';
export type CostsBy = Exclude<CostGroupBy, 'day'>;

export const PERIODS: readonly { value: CostsPeriod; label: string }[] = [
  { value: 'month', label: 'This month' },
  { value: 'today', label: 'Today' },
  { value: 'last30', label: 'Last 30 days' },
  { value: 'custom', label: 'Custom' },
];

// Offered beside the others only for one ticket, whose default is its whole history.
export const ALL_PERIOD = { value: 'all', label: 'All history' } as const;

export const TABS: readonly { id: CostsBy; label: string }[] = [
  { id: 'project', label: 'By project' },
  { id: 'account', label: 'By account' },
  { id: 'model', label: 'By model' },
  { id: 'ticket', label: 'By ticket' },
  { id: 'team', label: 'By team' },
];

export const DEFAULT_BY: CostsBy = 'project';
// The daemon refuses a longer range.
export const MAX_DAYS = 366;

// Marks a custom range that happens to equal a preset, which the days alone would turn into it.
const CUSTOM_PARAM = 'range';
const CUSTOM_VALUE = 'custom';
const DAY = /^\d{4}-\d{2}-\d{2}$/;
const TICKET = /^[A-Z][A-Z0-9]*-\d+$/;
const DAY_MS = 86_400_000;

// What the address holds: the range, the grouping of the tables and a ticket to look at alone.
export interface CostsFilter {
  period: CostsPeriod;
  from: string;
  to: string;
  by: CostsBy;
  ticket: string | null;
}

// A real calendar day as `YYYY-MM-DD`, else null.
function validDay(value: string | null): string | null {
  if (value === null || !DAY.test(value)) return null;
  const [y, m, d] = value.split('-').map(Number);
  return isoDay(new Date(y ?? 1970, (m ?? 1) - 1, d ?? 1, 12)) === value ? value : null;
}

export function monthStart(day: string): string {
  return `${day.slice(0, 8)}01`;
}

// Days from `from` to `to` counted on both ends.
export function spanDays(from: string, to: string): number {
  const at = (day: string) => {
    const [y, m, d] = day.split('-').map(Number);
    return Date.UTC(y ?? 1970, (m ?? 1) - 1, d ?? 1);
  };
  return Math.round((at(to) - at(from)) / DAY_MS) + 1;
}

export function presetRange(
  period: Exclude<CostsPeriod, 'custom' | 'all'>,
  today: string,
): { from: string; to: string } {
  if (period === 'today') return { from: today, to: today };
  if (period === 'last30') return { from: addDays(today, -29), to: today };
  return { from: monthStart(today), to: today };
}

function recognize(from: string, to: string, today: string): CostsPeriod {
  for (const period of ['month', 'last30', 'today'] as const) {
    const range = presetRange(period, today);
    if (range.from === from && range.to === to) return period;
  }
  return 'custom';
}

export function parseFilter(search: URLSearchParams, today: string): CostsFilter {
  const ticket = (search.get('ticket') ?? '').trim().toUpperCase();
  const by = TABS.find((tab) => tab.id === search.get('by'))?.id ?? DEFAULT_BY;
  const from = validDay(search.get('from'));
  const to = validDay(search.get('to'));
  const base = { by, ticket: TICKET.test(ticket) ? ticket : null };
  const chosen = search.get(CUSTOM_PARAM) === CUSTOM_VALUE;
  if (from === null && to === null) {
    return {
      ...base,
      period: base.ticket === null ? 'month' : 'all',
      from: monthStart(today),
      to: today,
    };
  }
  const last = to ?? today;
  const first = from ?? monthStart(last);
  return {
    ...base,
    period: chosen ? 'custom' : recognize(first, last, today),
    from: first,
    to: last,
  };
}

// The address of a filter; the default range and tab stay out.
export function filterParams(filter: CostsFilter): URLSearchParams {
  const params = new URLSearchParams();
  const wholeHistory = filter.ticket !== null && filter.period === 'all';
  const thisMonth = filter.ticket === null && filter.period === 'month';
  if (!wholeHistory && !thisMonth) {
    params.set('from', filter.from);
    params.set('to', filter.to);
  }
  if (filter.period === 'custom') params.set(CUSTOM_PARAM, CUSTOM_VALUE);
  if (filter.by !== DEFAULT_BY) params.set('by', filter.by);
  if (filter.ticket !== null) params.set('ticket', filter.ticket);
  return params;
}

// The filter with another period; a custom range starts from the one shown.
export function withPeriod(filter: CostsFilter, period: CostsPeriod, today: string): CostsFilter {
  if (period === 'custom' || period === 'all') return { ...filter, period };
  return { ...filter, period, ...presetRange(period, today) };
}

export function withEdge(filter: CostsFilter, edge: 'from' | 'to', day: string): CostsFilter {
  return { ...filter, period: 'custom', [edge]: day };
}

// The local refusal of a range the daemon would refuse.
export function rangeProblem(filter: CostsFilter): string | null {
  if (filter.period === 'all') return null;
  if (filter.from > filter.to) return 'From must not be after To.';
  if (spanDays(filter.from, filter.to) > MAX_DAYS) {
    return `A range covers at most ${String(MAX_DAYS)} days.`;
  }
  return null;
}

export function reportParams(filter: CostsFilter, groupBy: CostGroupBy): CostsParams {
  return {
    ...(filter.period === 'all' ? {} : { from: filter.from, to: filter.to }),
    groupBy,
    ticketKey: filter.ticket,
  };
}
