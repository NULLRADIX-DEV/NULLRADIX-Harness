import { STATUSES } from '../tickets/labels';
import type { Column, TicketCard, TicketStatus } from '../tickets/queries';
import { canDrop, statusOf } from './dragRules';

// A status is offered unless no selected card could take it; the rest are skipped one by one.
export function moveOptions(
  cards: readonly TicketCard[],
): { status: TicketStatus; open: boolean }[] {
  return STATUSES.map((status) => ({
    status,
    open: cards.some((card) => canDrop(card, status)),
  }));
}

export function movable(card: TicketCard, column: Column): boolean {
  return statusOf(column) !== null && canDrop(card, column);
}

const LISTED = 3;

// "ARC-1, ARC-2, ARC-3 +2 more"
export function listKeys(keys: readonly string[]): string {
  const shown = keys.slice(0, LISTED).join(', ');
  return keys.length > LISTED ? `${shown} +${String(keys.length - LISTED)} more` : shown;
}

export function tickets(count: number): string {
  return `${String(count)} ${count === 1 ? 'ticket' : 'tickets'}`;
}

export interface Tally {
  ok: number;
  failed: readonly string[];
  skipped: readonly string[];
  // why a ticket failed or was skipped, as "ARC-1: reason"
  notes?: readonly string[];
}

// "ARC-1: reason; ARC-2: reason; ARC-3: reason +2 more"
export function listNotes(notes: readonly string[]): string {
  const shown = notes.slice(0, LISTED).join('; ');
  return notes.length > LISTED ? `${shown} +${String(notes.length - LISTED)} more` : shown;
}

// "Moved 4 of 5 - 1 failed: ARC-3; 1 skipped: ARC-2"; `moved` follows what was done, if any.
export function partialMessage(verb: string, tally: Tally, moved = ''): string {
  const total = tally.ok + tally.failed.length + tally.skipped.length;
  const parts = [
    tally.failed.length > 0 && `${String(tally.failed.length)} failed: ${listKeys(tally.failed)}`,
    tally.skipped.length > 0 &&
      `${String(tally.skipped.length)} skipped: ${listKeys(tally.skipped)}`,
  ].filter(Boolean);
  const notes = tally.notes ?? [];
  const why = notes.length > 0 ? `. ${listNotes(notes)}` : '';
  const done = tally.ok > 0 ? moved : '';
  return `${verb} ${String(tally.ok)} of ${String(total)}${done} - ${parts.join('; ')}${why}`;
}
