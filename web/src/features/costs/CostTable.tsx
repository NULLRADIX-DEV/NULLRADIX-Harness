import { Link } from 'react-router';
import { formatCost } from '../dashboard/format';
import { TICKET_PARAM, type BoardVisit } from '../board/BoardPage';
import type { Board } from '../boards/queries';
import { QUESTION_PARAM } from '../questions/params';
import { formatTokens } from '../runs/format';
import { formatRuns } from './format';
import type { CostGroup } from './queries';
import type { CostsBy } from './range';

const NAME_HEADS: Readonly<Record<CostsBy, string>> = {
  project: 'Project',
  account: 'Account',
  model: 'Model',
  ticket: 'Ticket',
  team: 'Team',
};

const QUESTION_KEY = /^[A-Z][A-Z0-9]*-Q\d+$/;

export interface SubjectTarget {
  to: string;
  state?: BoardVisit;
}

// A question opens on the questions page, a ticket on the first board of its project.
export function subjectTarget(key: string, boards: readonly Board[] = []): SubjectTarget {
  if (QUESTION_KEY.test(key)) {
    return { to: `/questions?${QUESTION_PARAM}=${encodeURIComponent(key)}` };
  }
  const to = `/board?${TICKET_PARAM}=${encodeURIComponent(key)}`;
  const board = boards.find((candidate) => key.startsWith(`${candidate.projectKey}-`));
  return board ? { to, state: { visitBoard: board.id } } : { to };
}

function Tokens({ count }: { count: number }) {
  return <span title={String(count)}>{formatTokens(count)}</span>;
}

function Name({ by, group, boards }: { by: CostsBy; group: CostGroup; boards: readonly Board[] }) {
  if (by === 'ticket' && group.key !== 'none') {
    const { to, state } = subjectTarget(group.key, boards);
    return (
      <>
        <Link to={to} {...(state ? { state } : {})} className="mono">
          {group.key}
        </Link>
        <span className="cost-name-text muted">{group.label}</span>
      </>
    );
  }
  if (by === 'team' && group.key !== 'none') {
    return (
      <>
        <span>{group.label}</span>
        <span className="cost-name-text muted mono" title={group.key}>
          {group.key.slice(-6)}
        </span>
      </>
    );
  }
  return <span className={by === 'model' ? 'mono' : undefined}>{group.label}</span>;
}

// Groups as the daemon sends them, most expensive first; the bar shows the share of the first.
export function CostTable({
  by,
  groups,
  boards = [],
}: {
  by: CostsBy;
  groups: readonly CostGroup[];
  boards?: readonly Board[];
}) {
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
            <th scope="col" className="num col-tokens">
              Input
            </th>
            <th scope="col" className="num col-tokens">
              Output
            </th>
            <th scope="col" className="num col-tokens">
              Cache read
            </th>
            <th scope="col" className="num col-tokens">
              Cache write
            </th>
          </tr>
        </thead>
        <tbody>
          {groups.map((group) => (
            <tr key={group.key}>
              <th scope="row" className="cost-name">
                <Name by={by} group={group} boards={boards} />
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
                {formatRuns(group.runs)}
                {group.runsWithoutCost > 0 && (
                  <span className="cost-missing muted">{`${formatRuns(group.runsWithoutCost)} without cost`}</span>
                )}
              </td>
              <td className="num mono col-tokens">
                <Tokens count={group.inputTokens} />
              </td>
              <td className="num mono col-tokens">
                <Tokens count={group.outputTokens} />
              </td>
              <td className="num mono col-tokens">
                <Tokens count={group.cacheReadTokens} />
              </td>
              <td className="num mono col-tokens">
                <Tokens count={group.cacheWriteTokens} />
              </td>
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}
