import { Link } from 'react-router';
import { formatCost } from '../dashboard/format';
import { TICKET_PARAM } from '../board/BoardPage';
import { formatTokens } from '../runs/format';
import type { CostGroup } from './queries';
import type { CostsBy } from './range';

const NAME_HEADS: Readonly<Record<CostsBy, string>> = {
  project: 'Project',
  account: 'Account',
  model: 'Model',
  ticket: 'Ticket',
};

export function ticketLink(key: string): string {
  return `/board?${TICKET_PARAM}=${encodeURIComponent(key)}`;
}

function Tokens({ count }: { count: number }) {
  return <span title={String(count)}>{formatTokens(count)}</span>;
}

function Name({ by, group }: { by: CostsBy; group: CostGroup }) {
  if (by === 'ticket' && group.key !== 'none') {
    return (
      <>
        <Link to={ticketLink(group.key)} className="mono">
          {group.key}
        </Link>
        <span className="cost-name-text muted">{group.label}</span>
      </>
    );
  }
  return <span className={by === 'model' ? 'mono' : undefined}>{group.label}</span>;
}

// Groups by cost, dearest first as the daemon sends them; the bar shows the share of the dearest.
export function CostTable({ by, groups }: { by: CostsBy; groups: readonly CostGroup[] }) {
  const max = Math.max(0, ...groups.map((group) => group.costUsd));
  return (
    <div className="cost-table-wrap">
      <table className="cost-table">
        <caption className="visually-hidden">{`Cost ${NAME_HEADS[by].toLowerCase()}`}</caption>
        <thead>
          <tr>
            <th scope="col">{NAME_HEADS[by]}</th>
            <th scope="col" className="num">
              Cost
            </th>
            <th scope="col" className="num">
              Runs
            </th>
            <th scope="col" className="num">
              Input
            </th>
            <th scope="col" className="num">
              Output
            </th>
            <th scope="col" className="num">
              Cache read
            </th>
            <th scope="col" className="num">
              Cache write
            </th>
          </tr>
        </thead>
        <tbody>
          {groups.map((group) => (
            <tr key={group.key}>
              <th scope="row" className="cost-name">
                <Name by={by} group={group} />
              </th>
              <td className="num mono">
                {formatCost(group.costUsd)}
                <span
                  className="cost-share"
                  aria-hidden="true"
                  style={{ width: `${String(max > 0 ? (group.costUsd / max) * 100 : 0)}%` }}
                />
              </td>
              <td className="num mono">
                {group.runs}
                {group.runsWithoutCost > 0 && (
                  <span className="cost-missing muted">{`${String(group.runsWithoutCost)} without cost`}</span>
                )}
              </td>
              <td className="num mono">
                <Tokens count={group.inputTokens} />
              </td>
              <td className="num mono">
                <Tokens count={group.outputTokens} />
              </td>
              <td className="num mono">
                <Tokens count={group.cacheReadTokens} />
              </td>
              <td className="num mono">
                <Tokens count={group.cacheWriteTokens} />
              </td>
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}
