// `#ARC-12` in a text: a project key of 2 to 6 capitals or digits and a ticket number.
export const TICKET_REF = /^#([A-Z][A-Z0-9]{1,5})-(\d{1,9})(?![\w-])/;

// The stored form of a key: numbers have at least four digits, as `ARC-0012`.
export function ticketKey(project: string, number: string): string {
  return `${project}-${String(Number(number)).padStart(4, '0')}`;
}

export function ticketHref(key: string): string {
  return `/board?ticket=${encodeURIComponent(key)}`;
}

export interface RefQuery {
  // offset of the `#`
  start: number;
  query: string;
}

// The reference being typed before the caret, from a `#` at the start of a word.
export function refBefore(text: string, caret: number): RefQuery | null {
  const head = text.slice(Math.max(0, caret - 40), caret);
  const found = /(^|[\s([{])#([A-Za-z0-9-]*)$/.exec(head);
  if (!found) return null;
  const query = found[2] ?? '';
  return { start: caret - query.length - 1, query };
}

export interface TicketChoice {
  key: string;
  title: string;
}

// `arc-12` and `ARC-0012` mean the same ticket.
function bareKey(text: string): string {
  return text.toUpperCase().replace(/-0+(\d)/, '-$1');
}

// Tickets for a query: keys starting with it first, then titles containing it.
export function suggestTickets(
  tickets: readonly TicketChoice[],
  query: string,
  limit = 8,
): TicketChoice[] {
  const wanted = query.trim();
  const key = bareKey(wanted);
  const word = wanted.toLowerCase();
  const byKey = tickets.filter(
    (ticket) => bareKey(ticket.key).startsWith(key) || ticket.key.startsWith(wanted.toUpperCase()),
  );
  const byTitle =
    wanted === ''
      ? []
      : tickets.filter(
          (ticket) => !byKey.includes(ticket) && ticket.title.toLowerCase().includes(word),
        );
  return [...byKey, ...byTitle].slice(0, limit);
}
