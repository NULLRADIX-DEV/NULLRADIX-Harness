import type { BadgeTone } from '../../shared/ui/Badge';
import type { SelectOption } from '../../shared/ui/Select';
import type { Column, Priority, TicketStatus } from './queries';

export const COLUMNS: readonly Column[] = [
  'backlog',
  'waiting',
  'in-planning',
  'planned',
  'in-progress',
  'blocked',
  'done',
  'not-needed',
];

export const STATUSES: readonly TicketStatus[] = [
  'backlog',
  'in-planning',
  'planned',
  'in-progress',
  'blocked',
  'done',
  'not-needed',
];

export const PRIORITIES: readonly Priority[] = ['urgent', 'high', 'normal', 'low'];

export const COLUMN_LABELS: Readonly<Record<Column, string>> = {
  backlog: 'Backlog',
  waiting: 'Waiting',
  'in-planning': 'In planning',
  planned: 'Planned',
  'in-progress': 'In progress',
  blocked: 'Blocked',
  done: 'Done',
  'not-needed': 'Not needed',
};

export const PRIORITY_LABELS: Readonly<Record<Priority, string>> = {
  urgent: 'Urgent',
  high: 'High',
  normal: 'Normal',
  low: 'Low',
};

export const PRIORITY_TONE: Readonly<Record<Priority, BadgeTone>> = {
  urgent: 'danger',
  high: 'blocked',
  normal: 'neutral',
  low: 'neutral',
};

export const STATUS_OPTIONS: readonly SelectOption[] = STATUSES.map((status) => ({
  value: status,
  label: COLUMN_LABELS[status],
}));

export const PRIORITY_OPTIONS: readonly SelectOption[] = PRIORITIES.map((priority) => ({
  value: priority,
  label: PRIORITY_LABELS[priority],
}));

export function isStatus(value: string): value is TicketStatus {
  return (STATUSES as readonly string[]).includes(value);
}

export function isPriority(value: string): value is Priority {
  return (PRIORITIES as readonly string[]).includes(value);
}

export function splitList(text: string, separator = ','): string[] {
  return text
    .split(separator)
    .map((item) => item.trim())
    .filter((item) => item !== '');
}

// Tickets per column, each in the order the daemon returned them.
export function byColumn<T extends { column: Column }>(
  tickets: readonly T[],
): ReadonlyMap<Column, T[]> {
  const columns = new Map<Column, T[]>(COLUMNS.map((column) => [column, []]));
  for (const ticket of tickets) columns.get(ticket.column)?.push(ticket);
  return columns;
}
