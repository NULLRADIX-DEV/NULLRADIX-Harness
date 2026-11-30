import { COLUMNS, COLUMN_LABELS } from '../tickets/labels';
import type { Column, TicketStatus } from '../tickets/queries';

// Finished tickets need nothing any more: their dependencies are read only and never offered.
export const CLOSED_STATUSES: readonly TicketStatus[] = ['done', 'not-needed'];

export const CYCLE_REASON = 'depends on this ticket';

// At most this many matches show; a narrower search finds the rest.
export const PICKER_LIMIT = 50;

export interface PickerTicket {
  key: string;
  title: string;
  status: TicketStatus;
  column: Column;
}

export interface PickerEntry {
  key: string;
  title: string;
  disabled: boolean;
  reason: string | null;
}

export interface PickerGroup {
  column: Column;
  title: string;
  entries: PickerEntry[];
}

// The ticket getting dependencies; a ticket not yet created has no key.
export interface PickerTarget {
  projectId: string;
  boardId: string;
  key: string | null;
  dependsOn: readonly string[];
}

export interface PickerResult {
  groups: PickerGroup[];
  // Matches left out beyond the limit.
  more: number;
}

export function canEditDependencies(ticket: { status: TicketStatus }): boolean {
  return !CLOSED_STATUSES.includes(ticket.status);
}

// `arc-7`, `ARC-0007` and `7` all name ARC-0007.
const KEY_QUERY = /^(?:([a-z][a-z0-9]*)-)?0*(\d+)$/i;

// A blank query matches all; else the key by number, or the key or title by text.
export function matchesTicket(ticket: { key: string; title: string }, query: string): boolean {
  const text = query.trim().toLowerCase();
  if (text === '') return true;
  const key = ticket.key.toLowerCase();
  if (key.includes(text) || ticket.title.toLowerCase().includes(text)) return true;
  const asked = KEY_QUERY.exec(text);
  const own = KEY_QUERY.exec(key);
  if (!asked || !own) return false;
  return Number(asked[2]) === Number(own[2]) && (asked[1] === undefined || asked[1] === own[1]);
}

// Open board tickets but itself and listed ones, by column; cycle candidates stay but are locked.
export function pickerGroups(
  ticket: { key: string | null; dependsOn: readonly string[] },
  candidates: readonly PickerTicket[],
  dependents: ReadonlySet<string>,
  query: string,
  limit = PICKER_LIMIT,
): PickerResult {
  const listed = new Set(ticket.dependsOn);
  const offered = candidates.filter(
    (candidate) =>
      candidate.key !== ticket.key &&
      !listed.has(candidate.key) &&
      !CLOSED_STATUSES.includes(candidate.status) &&
      matchesTicket(candidate, query),
  );
  const shown = new Set(offered.slice(0, limit).map((candidate) => candidate.key));
  const groups = COLUMNS.map((column) => ({
    column,
    title: COLUMN_LABELS[column],
    entries: offered
      .filter((candidate) => candidate.column === column && shown.has(candidate.key))
      .map((candidate) => {
        const disabled = dependents.has(candidate.key);
        return {
          key: candidate.key,
          title: candidate.title,
          disabled,
          reason: disabled ? CYCLE_REASON : null,
        };
      }),
  })).filter((group) => group.entries.length > 0);
  return { groups, more: offered.length - shown.size };
}
