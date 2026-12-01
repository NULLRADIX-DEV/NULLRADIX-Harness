import { useQuery } from '@tanstack/react-query';
import { Link, type To } from 'react-router';
import { inboxQuery, type InboxKind } from '../inbox/queries';
import { RUN_LIST_LIMIT, runsQuery } from '../runs/queries';
import { APPROVAL_KINDS, BLOCKED_KINDS } from './TodoColumn';

function inboxLink(boardId: string | null, kind: string): string {
  const search = new URLSearchParams({ kind });
  if (boardId) search.set('board', boardId);
  return `/inbox?${search.toString()}`;
}

function AttentionItem({
  label,
  count,
  status,
  to,
  scope,
}: {
  label: string;
  count: number | undefined;
  status: 'pending' | 'error' | 'success';
  to: To;
  scope?: string;
}) {
  const item = (
    <>
      <span className="dash-attention-label">
        <span>{label}</span>
        {scope && <small>{scope}</small>}
      </span>
      {count === undefined ? (
        <span className="muted">{status === 'error' ? 'Unavailable' : 'Loading...'}</span>
      ) : (
        <strong className={count > 0 ? 'dash-attention-count active' : 'dash-attention-count'}>
          {count}
        </strong>
      )}
    </>
  );
  return (
    <li>
      {count === undefined ? (
        <div className="dash-attention-item">{item}</div>
      ) : (
        <Link className="dash-attention-item" to={to}>
          {item}
        </Link>
      )}
    </li>
  );
}

export function AttentionSummary({
  boardId,
  failedRunsTo,
}: {
  boardId: string | null;
  failedRunsTo: To;
}) {
  const inbox = useQuery(inboxQuery(boardId));
  const runs = useQuery(runsQuery());
  const countInbox = (kinds: readonly InboxKind[]) =>
    inbox.isSuccess
      ? inbox.data.items.filter((item) => kinds.includes(item.kind)).length
      : undefined;

  return (
    <section className="dash-attention" aria-labelledby="dash-attention">
      <h2 id="dash-attention">Needs attention</h2>
      <ul className="dash-attention-list">
        <AttentionItem
          label="Reviews & approvals"
          status={inbox.status}
          count={countInbox(APPROVAL_KINDS)}
          to={inboxLink(boardId, APPROVAL_KINDS.join(','))}
        />
        <AttentionItem
          label="Blocked tickets"
          status={inbox.status}
          count={countInbox(BLOCKED_KINDS)}
          to={inboxLink(boardId, BLOCKED_KINDS.join(','))}
        />
        <AttentionItem
          label="Recent failed runs"
          scope={`Last ${String(RUN_LIST_LIMIT)} runs across all boards`}
          status={runs.status}
          count={
            runs.isSuccess ? runs.data.filter((run) => run.status === 'failed').length : undefined
          }
          to={failedRunsTo}
        />
      </ul>
    </section>
  );
}
