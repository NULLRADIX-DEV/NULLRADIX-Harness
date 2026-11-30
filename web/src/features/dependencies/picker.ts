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

export const TYPED_REASON = 'not on this board or finished; the daemon checks it';

export interface PickerResult {
  groups: PickerGroup[];
  // A full key typed by hand for a ticket not offered, such as one on another board.
  typed: PickerEntry | null;
  // Matches left out beyond the limit.
  more: number;
}

export function canEditDependencies(ticket: { status: TicketStatus }): boolean {
  return !CLOSED_STATUSES.includes(ticket.status);
}

// Longer searches are cut; no key or title needs more.
export const SEARCH_MAX = 100;

// `arc-7`, `ARC-0007` and `7` all name ARC-0007.
const KEY_QUERY = /^(?:([a-z][a-z0-9]*)-)?(\d+)$/i;

export interface TicketQuery {
  text: string;
  // The project and number when the text reads as a key.
  project: string | null;
  number: number | null;
}

export function parseQuery(query: string): TicketQuery {
  const text = query.trim().slice(0, SEARCH_MAX).toLowerCase();
  const key = KEY_QUERY.exec(text);
  return { text, project: key?.[1] ?? null, number: key?.[2] ? Number(key[2]) : null };
}

// The key names the asked number, and the asked project when one is given.
export function keyMatches(ticket: { key: string }, query: TicketQuery): boolean {
  if (query.number === null) return false;
  const dash = ticket.key.lastIndexOf('-');
  const project = ticket.key.slice(0, dash).toLowerCase();
  return (
    Number(ticket.key.slice(dash + 1)) === query.number &&
    (query.project === null || query.project === project)
  );
}

// A blank query matches all; else the key by number, or the key or title by text.
export function matchesTicket(ticket: { key: string; title: string }, query: TicketQuery): boolean {
  if (query.text === '') return true;
  return (
    ticket.key.toLowerCase().includes(query.text) ||
    ticket.title.toLowerCase().includes(query.text) ||
    keyMatches(ticket, query)
  );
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
  const asked = parseQuery(query);
  const offered = candidates.filter(
    (candidate) =>
      candidate.key !== ticket.key &&
      !listed.has(candidate.key) &&
      !CLOSED_STATUSES.includes(candidate.status) &&
      matchesTicket(candidate, asked),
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
  return {
    groups,
    typed: typedEntry(ticket, listed, offered, dependents, asked),
    more: offered.length - shown.size,
  };
}

function typedEntry(
  ticket: { key: string | null },
  listed: ReadonlySet<string>,
  offered: readonly PickerTicket[],
  dependents: ReadonlySet<string>,
  asked: TicketQuery,
): PickerEntry | null {
  if (asked.project === null || asked.number === null) return null;
  const key = `${asked.project.toUpperCase()}-${String(asked.number).padStart(4, '0')}`;
  const taken = key === ticket.key || listed.has(key) || dependents.has(key);
  if (taken || offered.some((candidate) => candidate.key === key)) return null;
  return { key, title: TYPED_REASON, disabled: false, reason: null };
}
