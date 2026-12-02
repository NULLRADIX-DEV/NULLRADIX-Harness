import { useQuery } from '@tanstack/react-query';
import { Link } from 'react-router';
import { accountsQuery } from '../accounts/queries';
import { useActiveWork, type ActiveWork } from '../runs/activeWork';
import { RunningRow } from '../runs/RunningRow';
import { Skeleton, SkeletonGroup } from '../../shared/ui/Skeleton';

function WorkCard({ work, accountName }: { work: ActiveWork; accountName: string | null }) {
  const detail = [accountName, work.model].filter(Boolean).join(' / ');
  return (
    <li className="running-card">
      <Link to={`/board?ticket=${encodeURIComponent(work.ticketKey)}`} className="running-link">
        <span className="card-id">{work.ticketKey}</span>
        <span className="running-title">{work.title ?? work.label}</span>
      </Link>
      <RunningRow work={work} />
      {detail && <span className="muted running-detail">{detail}</span>}
    </li>
  );
}

function Cards({ items }: { items: readonly ActiveWork[] }) {
  const accounts = useQuery(accountsQuery());
  const names = new Map(accounts.data?.items.map((account) => [account.id, account.name]));
  return (
    <section className="running-now" aria-labelledby="running-now-title">
      <h2 id="running-now-title" className="running-now-title">
        Running now
      </h2>
      <ul className="running-cards">
        {items.map((work) => (
          <WorkCard
            key={`${work.source}-${work.id}-${work.ticketKey}`}
            work={work}
            accountName={work.accountId === null ? null : (names.get(work.accountId) ?? null)}
          />
        ))}
      </ul>
    </section>
  );
}

// Agents at work on tickets; nothing is drawn while none runs.
export function RunningNow() {
  const { items, pending } = useActiveWork();
  if (pending) {
    return (
      <SkeletonGroup label="running agents">
        <Skeleton variant="block" height="64px" />
      </SkeletonGroup>
    );
  }
  if (items.length === 0) return null;
  return <Cards items={items} />;
}
