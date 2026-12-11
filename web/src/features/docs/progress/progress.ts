import { plain } from '../docHeadings';
import type { DocItem, DocSection } from '../queries';
import type { DocTicket, SpecProgress } from './queries';

// The counts of the tickets of one or more specs.
export type Counts = Pick<
  SpecProgress,
  'total' | 'done' | 'blocked' | 'waiting' | 'inProgress' | 'open' | 'notNeeded'
>;

export type TicketGroup = 'open' | 'blocked' | 'done';

// The most chips one heading shows before "+n".
export const CHIPS_MAX = 5;

const EMPTY: Counts = {
  total: 0,
  done: 0,
  blocked: 0,
  waiting: 0,
  inProgress: 0,
  open: 0,
  notNeeded: 0,
};

// The rows by spec, so a document finds its own without a scan of all.
export function bySpec(rows: readonly SpecProgress[]): ReadonlyMap<string, SpecProgress> {
  return new Map(rows.map((row) => [row.spec, row]));
}

// The rows of the document's spec names added up; null when no row belongs to it.
export function progressOf(
  specNames: readonly string[],
  rows: ReadonlyMap<string, SpecProgress>,
): Counts | null {
  const matching = [...new Set(specNames)].flatMap((name) => rows.get(name) ?? []);
  if (matching.length === 0) return null;
  return matching.reduce<Counts>(
    (sum, row) => ({
      total: sum.total + row.total,
      done: sum.done + row.done,
      blocked: sum.blocked + row.blocked,
      waiting: sum.waiting + row.waiting,
      inProgress: sum.inProgress + row.inProgress,
      open: sum.open + row.open,
      notNeeded: sum.notNeeded + row.notNeeded,
    }),
    EMPTY,
  );
}

function droppedText(counts: Counts): string {
  return counts.notNeeded > 0 ? ` (${String(counts.notNeeded)} not needed)` : '';
}

// What the pie says: "2 of 5 done, 1 blocked, 0 waiting", or that there are no tickets.
export function progressText(counts: Counts): string {
  const head =
    counts.total === 0
      ? 'No tickets'
      : `${String(counts.done)} of ${String(counts.total)} done, ${String(counts.blocked)} blocked, ${String(counts.waiting)} waiting`;
  return head + droppedText(counts);
}

// What the bar says: the pie text and the two groups it leaves out.
export function detailText(counts: Counts): string {
  if (counts.total === 0) return progressText(counts);
  const head = progressText({ ...counts, notNeeded: 0 });
  return `${head}, ${String(counts.inProgress)} in progress, ${String(counts.open)} open${droppedText(counts)}`;
}

// The tab of a ticket: not needed counts as done, everything ahead of the work as open.
export function ticketGroup(ticket: Pick<DocTicket, 'column'>): TicketGroup {
  if (ticket.column === 'blocked') return 'blocked';
  if (ticket.column === 'done' || ticket.column === 'not-needed') return 'done';
  return 'open';
}

export function groupTickets(
  tickets: readonly DocTicket[],
): Record<TicketGroup, readonly DocTicket[]> {
  return {
    open: tickets.filter((ticket) => ticketGroup(ticket) === 'open'),
    blocked: tickets.filter((ticket) => ticketGroup(ticket) === 'blocked'),
    done: tickets.filter((ticket) => ticketGroup(ticket) === 'done'),
  };
}

// Done of the tickets that are needed, as the bar counts them.
export function ringOf(tickets: readonly DocTicket[]): { done: number; total: number } {
  const needed = tickets.filter((ticket) => ticket.column !== 'not-needed');
  return { done: needed.filter((ticket) => ticket.column === 'done').length, total: needed.length };
}

// The first section whose heading reads as the given one; null when the document has none.
export function sectionOf(sections: readonly DocSection[], heading: string | null | undefined) {
  if (heading == null) return null;
  const wanted = plain(heading);
  if (wanted === '') return null;
  const index = sections.findIndex((section) => plain(section.heading) === wanted);
  return index === -1 ? null : index;
}

// The tickets that name a heading, by the heading as it reads.
export function ticketsByHeading(tickets: readonly DocTicket[]): Map<string, DocTicket[]> {
  const found = new Map<string, DocTicket[]>();
  for (const ticket of tickets) {
    const name = ticket.heading == null ? '' : plain(ticket.heading);
    if (name === '') continue;
    found.set(name, [...(found.get(name) ?? []), ticket]);
  }
  return found;
}

// The chips of a heading: at most five, and how many more there are.
export function chipsOf(tickets: readonly DocTicket[]): {
  shown: readonly DocTicket[];
  more: number;
} {
  return { shown: tickets.slice(0, CHIPS_MAX), more: Math.max(0, tickets.length - CHIPS_MAX) };
}

// The first document of the list that names the spec.
export function documentOf(spec: string, docs: readonly DocItem[]): DocItem | undefined {
  return docs.find((doc) => doc.specNames.includes(spec));
}
