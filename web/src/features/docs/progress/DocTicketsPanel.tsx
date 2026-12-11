import type { UseQueryResult } from '@tanstack/react-query';
import { useState, type RefObject } from 'react';
import { Link } from 'react-router';
import { Alert } from '../../../shared/ui/Alert';
import { Progress } from '../../../shared/ui/Progress';
import { Skeleton, SkeletonGroup } from '../../../shared/ui/Skeleton';
import { Tabs } from '../../../shared/ui/Tabs';
import { COLUMN_LABELS } from '../../tickets/labels';
import { headingFor, markedHeadings } from '../docHeadings';
import type { DocSection } from '../queries';
import { groupTickets, ringOf, sectionOf, type TicketGroup } from './progress';
import type { DocTicket, DocTickets } from './queries';
import './progress.css';

export const NO_TICKETS = 'No tickets belong to this document.';
export const TRUNCATED = 'Only the first 500 tickets are shown.';
const EMPTY: Readonly<Record<TicketGroup, string>> = {
  open: 'No open tickets.',
  blocked: 'No blocked tickets.',
  done: 'No finished tickets.',
};

// A ring of the finished share; the slot Progress of a theme may replace it.
function Ring({ done, total }: { done: number; total: number }) {
  const radius = 15;
  const circumference = 2 * Math.PI * radius;
  return (
    <Progress done={done} total={total} label="Tickets done" caption="tickets done">
      <div className="docs-ring">
        <svg
          className="docs-ring-svg"
          width="40"
          height="40"
          viewBox="0 0 40 40"
          role="progressbar"
          aria-label="Tickets done"
          aria-valuemin={0}
          aria-valuemax={total}
          aria-valuenow={done}
        >
          <circle className="docs-ring-ground" cx="20" cy="20" r={radius} />
          <circle
            className="docs-ring-done"
            cx="20"
            cy="20"
            r={radius}
            strokeDasharray={`${String((done / total) * circumference)} ${String(circumference)}`}
            transform="rotate(-90 20 20)"
          />
        </svg>
        <span className="docs-ring-text">
          {done} of {total} done
        </span>
      </div>
    </Progress>
  );
}

// The tickets that came from the open document, by state, with a ring of how far they are.
export function DocTicketsPanel({
  query,
  sections,
  articleRef,
  onJump,
}: {
  query: UseQueryResult<DocTickets>;
  // null while the text of the document is not there; a title then has no place to go to
  sections: readonly DocSection[] | null;
  articleRef: RefObject<HTMLElement | null>;
  // the person went to a heading
  onJump?: () => void;
}) {
  const [tab, setTab] = useState<TicketGroup>('open');
  const items = query.data?.items ?? [];
  const groups = groupTickets(items);
  const ring = ringOf(items);

  function jump(heading: string | null | undefined) {
    const root = articleRef.current;
    const index = sections === null ? null : sectionOf(sections, heading);
    if (root === null || sections === null || index === null) return;
    headingFor(markedHeadings(root), sections, index)?.scrollIntoView({ block: 'start' });
    onJump?.();
  }

  function row(ticket: DocTicket) {
    const column = COLUMN_LABELS[ticket.column];
    const reachable = sections !== null && sectionOf(sections, ticket.heading) !== null;
    return (
      <li key={ticket.key} className="docs-ticket">
        <div className="docs-ticket-head">
          <Link to={`/open/ticket/${ticket.key}`} className="docs-ticket-key mono">
            {ticket.key}
          </Link>
          <span className="docs-ticket-status" data-status={ticket.column}>
            <span className="docs-ticket-dot" aria-hidden="true" />
            {column}
          </span>
        </div>
        {reachable ? (
          <button
            type="button"
            className="docs-ticket-title"
            title={`Go to ${ticket.heading ?? ''}`}
            onClick={() => {
              jump(ticket.heading);
            }}
          >
            {ticket.title}
          </button>
        ) : (
          <span className="docs-ticket-title">{ticket.title}</span>
        )}
      </li>
    );
  }

  function body() {
    if (query.isPending) {
      return (
        <SkeletonGroup label="the tickets" className="skeleton-stack">
          <Skeleton variant="block" height="72px" />
        </SkeletonGroup>
      );
    }
    if (query.isError) {
      return (
        <Alert
          tone="danger"
          title="Could not load the tickets."
          onRetry={() => {
            void query.refetch();
          }}
        />
      );
    }
    if (items.length === 0) return <p className="muted docs-tools-note">{NO_TICKETS}</p>;
    const shown = groups[tab];
    return (
      <>
        {ring.total > 0 && <Ring done={ring.done} total={ring.total} />}
        <Tabs
          label="Ticket state"
          tabs={[
            { id: 'open', label: `Open ${String(groups.open.length)}` },
            { id: 'blocked', label: `Blocked ${String(groups.blocked.length)}` },
            { id: 'done', label: `Done ${String(groups.done.length)}` },
          ]}
          value={tab}
          onChange={setTab}
          className="docs-tickets-tabs"
          panelClassName="docs-tickets-list"
        >
          {shown.length === 0 ? (
            <p className="muted docs-tools-note">{EMPTY[tab]}</p>
          ) : (
            <ul>{shown.map(row)}</ul>
          )}
        </Tabs>
        {query.data.truncated && <p className="muted docs-tools-note">{TRUNCATED}</p>}
      </>
    );
  }

  return (
    <section className="docs-tickets" aria-label="Tickets">
      <h2 className="docs-tools-title">Tickets</h2>
      {body()}
    </section>
  );
}
