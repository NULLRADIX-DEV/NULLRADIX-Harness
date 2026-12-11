import { useLayoutEffect, useState, type ReactNode, type RefObject } from 'react';
import { createPortal } from 'react-dom';
import { Link } from 'react-router';
import { COLUMN_LABELS } from '../../tickets/labels';
import { plain } from '../docHeadings';
import { chipsOf, ticketsByHeading } from './progress';
import type { DocTicket } from './queries';
import './progress.css';

interface Slot {
  name: string;
  node: HTMLElement;
  tickets: readonly DocTicket[];
}

const NONE: readonly Slot[] = [];

// The text of a chip is drawn from `data-key`, so it never enters the text of the heading.
function Chips({ tickets }: { tickets: readonly DocTicket[] }) {
  const { shown, more } = chipsOf(tickets);
  return (
    <>
      {shown.map((ticket) => {
        const column = COLUMN_LABELS[ticket.column];
        return (
          <Link
            key={ticket.key}
            to={`/open/ticket/${ticket.key}`}
            className="docs-ticket-chip"
            data-status={ticket.column}
            data-key={ticket.key}
            title={`${ticket.title} (${column})`}
            aria-label={`${ticket.key}, ${column}`}
          />
        );
      })}
      {more > 0 && (
        <span
          role="img"
          className="docs-ticket-more"
          data-text={`+${String(more)}`}
          aria-label={more === 1 ? '1 more ticket' : `${String(more)} more tickets`}
        />
      )}
    </>
  );
}

// A span at the end of the first heading of each text a ticket names, and the tickets it takes.
function spansFor(node: HTMLElement | null, tickets: readonly DocTicket[]): readonly Slot[] {
  const wanted = ticketsByHeading(tickets);
  if (node === null || wanted.size === 0) return NONE;
  const made: Slot[] = [];
  const seen = new Set<string>();
  for (const heading of node.querySelectorAll<HTMLElement>('.md :is(h1, h2, h3, h4, h5, h6)')) {
    const name = plain(heading.textContent);
    const found = wanted.get(name);
    if (found === undefined || seen.has(name)) continue;
    seen.add(name);
    const span = document.createElement('span');
    span.className = 'docs-heading-tickets';
    heading.append(span);
    made.push({ name, node: span, tickets: found });
  }
  return made;
}

// Chips at the first heading of each text a ticket names; the owner of `root` calls it.
export function useHeadingTickets(
  root: RefObject<HTMLElement | null>,
  // the text the headings were rendered from; a new text builds them again
  source: string,
  tickets: readonly DocTicket[],
): ReactNode {
  const [slots, setSlots] = useState(NONE);

  useLayoutEffect(() => {
    const made = spansFor(root.current, tickets);
    // eslint-disable-next-line react-hooks/set-state-in-effect -- made before paint
    setSlots(made);
    return () => {
      for (const slot of made) slot.node.remove();
    };
  }, [root, source, tickets]);

  return slots.map((slot) => createPortal(<Chips tickets={slot.tickets} />, slot.node, slot.name));
}
