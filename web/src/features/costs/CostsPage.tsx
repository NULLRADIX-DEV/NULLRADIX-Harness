import { keepPreviousData, useQuery, type UseQueryResult } from '@tanstack/react-query';
import { Link, useSearchParams } from 'react-router';
import { ApiProblemError } from '../../shared/api/errors';
import { problemMessage } from '../../shared/api/problemMessage';
import { Alert } from '../../shared/ui/Alert';
import { EmptyState } from '../../shared/ui/EmptyState';
import { FieldError } from '../../shared/ui/FormError';
import { Segmented } from '../../shared/ui/Segmented';
import { Skeleton, SkeletonGroup } from '../../shared/ui/Skeleton';
import { Tabs } from '../../shared/ui/Tabs';
import { addDays, formatCost, formatDay, isoDay } from '../dashboard/format';
import { formatTokens } from '../runs/format';
import { boardsQuery, type Board } from '../boards/queries';
import { BudgetBanner } from './BudgetBanner';
import { BudgetsPanel } from './BudgetsPanel';
import { CostTable, subjectTarget } from './CostTable';
import { formatRuns } from './format';
import { CostsChart } from './CostsChart';
import { costsQuery, type CostReport, type CostTotals } from './queries';
import {
  ALL_PERIOD,
  MAX_DAYS,
  PERIODS,
  TABS,
  filterParams,
  parseFilter,
  rangeProblem,
  reportParams,
  withEdge,
  withPeriod,
  type CostsBy,
  type CostsFilter,
  type CostsPeriod,
} from './range';
import './costs.css';

// "By project", with the "By " dropped on narrow screens.
const TAB_ITEMS = TABS.map((tab) => ({
  id: tab.id,
  label: (
    <>
      <span className="tab-by">By</span> <span className="tab-word">{tab.label.slice(3)}</span>
    </>
  ),
}));

const HINT = "Cost is Claude's API price; on Pro or Max plans it is not billed per run.";
const RANGE_ERROR_ID = 'costs-range-error';

function Tile({
  label,
  value,
  exact,
  warn = false,
}: {
  label: string;
  value: string;
  exact?: string;
  warn?: boolean;
}) {
  return (
    <div className="cost-tile" title={exact}>
      <dt>{label}</dt>
      <dd className={`mono${warn ? ' tone-warn' : ''}`}>{value}</dd>
    </div>
  );
}

function Totals({ total }: { total: CostTotals }) {
  const tokens = (label: string, count: number) => (
    <Tile label={label} value={formatTokens(count)} exact={String(count)} />
  );
  return (
    <section className="dash-card costs-totals" aria-labelledby="costs-totals">
      <h2 id="costs-totals">Totals</h2>
      <dl className="cost-tiles">
        <Tile label="Cost" value={formatCost(total.costUsd)} />
        <Tile label="Runs" value={formatRuns(total.runs)} />
        <Tile
          label="Runs without cost"
          value={formatRuns(total.runsWithoutCost)}
          warn={total.runsWithoutCost > 0}
        />
        {tokens('Input tokens', total.inputTokens)}
        {tokens('Output tokens', total.outputTokens)}
        {tokens('Cache reads', total.cacheReadTokens)}
        {tokens('Cache writes', total.cacheWriteTokens)}
      </dl>
      <p className="muted costs-hint">{HINT}</p>
    </section>
  );
}

// The filter without its ticket; the whole history of a ticket becomes this month.
function allTickets(filter: CostsFilter, today: string): CostsFilter {
  const open = { ...filter, ticket: null };
  return filter.period === 'all' ? withPeriod(open, 'month', today) : open;
}

// The server refusing the range: the fields it names, else both dates.
function rangeFault(error: unknown): { message: string; fields: readonly string[] } | null {
  if (!(error instanceof ApiProblemError) || error.code !== 'costs-range-invalid') return null;
  const named = error.fields.map((field) => field.field).filter((f) => f === 'from' || f === 'to');
  return { message: error.detail, fields: named.length > 0 ? named : ['from', 'to'] };
}

function RangeInputs({
  filter,
  today,
  fault,
  onEdge,
}: {
  filter: CostsFilter;
  today: string;
  fault: { message: string; fields: readonly string[] } | null;
  onEdge: (edge: 'from' | 'to', value: string) => void;
}) {
  const bad = (edge: 'from' | 'to') => (fault?.fields.includes(edge) ? true : undefined);
  const edge = (name: 'from' | 'to', label: string, min: string | undefined) => (
    <input
      type="date"
      aria-label={label}
      aria-invalid={bad(name)}
      aria-describedby={bad(name) ? RANGE_ERROR_ID : undefined}
      value={filter[name]}
      min={min}
      max={today}
      onChange={(event) => {
        if (event.target.value !== '') onEdge(name, event.target.value);
      }}
    />
  );
  return (
    <div className="costs-range" role="group" aria-label="Custom range">
      {edge('from', 'From', addDays(filter.to, -(MAX_DAYS - 1)))}
      <span aria-hidden="true">-</span>
      {edge('to', 'To', undefined)}
    </div>
  );
}

// What the cut list holds, by grouping; only tickets and teams are cut.
const MORE_NOUN: Readonly<Record<CostsBy, string>> = {
  project: 'projects',
  account: 'accounts',
  model: 'models',
  ticket: 'tickets',
  team: 'teams',
};

function Groups({
  filter,
  query,
  boards,
}: {
  filter: CostsFilter;
  query: UseQueryResult<CostReport>;
  boards: readonly Board[];
}) {
  if (query.status === 'pending') return <Skeleton variant="block" height="160px" />;
  if (query.status === 'error') {
    return (
      <Alert
        tone="danger"
        title={problemMessage(query.error, {}, 'Could not load the costs.') ?? 'Could not load.'}
        onRetry={() => {
          void query.refetch();
        }}
      />
    );
  }
  return (
    <>
      <CostTable by={filter.by} groups={query.data.items} boards={boards} />
      {query.data.more && (
        <p className="muted costs-more">
          Showing the 200 most expensive {MORE_NOUN[filter.by]}; the totals include every run.
        </p>
      )}
    </>
  );
}

function Loading() {
  return (
    <SkeletonGroup label="the costs" className="skeleton-stack">
      <Skeleton variant="block" height="96px" />
      <Skeleton variant="block" height="240px" />
    </SkeletonGroup>
  );
}

// What the agents cost over a range, by day, project, account, model, ticket and team.
export function CostsPage({ today }: { today?: Date }) {
  const day = isoDay(today ?? new Date());
  const [search, setSearch] = useSearchParams();
  const filter = parseFilter(search, day);
  const refused = rangeProblem(filter);
  const boards = useQuery(boardsQuery()).data ?? [];
  const ready = refused === null;
  const perDay = useQuery({
    ...costsQuery(reportParams(filter, 'day')),
    enabled: ready,
    placeholderData: keepPreviousData,
  });
  const grouped = useQuery({
    ...costsQuery(reportParams(filter, filter.by)),
    enabled: ready,
    // the last table stays only while its grouping is the one asked for
    placeholderData: (previous) => (previous?.groupBy === filter.by ? previous : undefined),
  });

  function change(next: CostsFilter) {
    setSearch(filterParams(next), { replace: true });
  }

  const ticketTo = subjectTarget(filter.ticket ?? '', boards);
  const periods = [...PERIODS, ...(filter.ticket === null ? [] : [ALL_PERIOD])];
  const fault = ready ? rangeFault(perDay.error) : null;
  const rangeMessage = refused ?? fault?.message ?? null;
  const markers = refused === null ? fault : { message: refused, fields: ['from', 'to'] };
  const failure = fault === null && perDay.error ? perDay.error : null;
  const report = ready ? perDay.data : undefined;
  const stale = ready && (perDay.isPlaceholderData || grouped.isPlaceholderData);

  return (
    <div className="page costs">
      <header className="costs-head">
        <h1>Costs</h1>
        <Segmented<CostsPeriod>
          label="Range"
          value={filter.period}
          options={periods}
          onChange={(period) => {
            change(withPeriod(filter, period, day));
          }}
        />
        {filter.period === 'custom' && (
          <RangeInputs
            filter={filter}
            today={day}
            fault={markers}
            onEdge={(edge, value) => {
              change(withEdge(filter, edge, value));
            }}
          />
        )}
      </header>
      <FieldError id={RANGE_ERROR_ID} message={rangeMessage ?? undefined} />
      <BudgetBanner link={false} />
      <BudgetsPanel />
      {filter.ticket !== null && (
        <p className="costs-ticket">
          <span>Runs of </span>
          <Link
            to={ticketTo.to}
            {...(ticketTo.state ? { state: ticketTo.state } : {})}
            className="mono"
          >
            {filter.ticket}
          </Link>
          <span> only. </span>
          <Link to={{ search: filterParams(allTickets(filter, day)).toString() }}>
            Show all tickets
          </Link>
        </p>
      )}
      {ready && perDay.status === 'pending' && <Loading />}
      {failure !== null && (
        <Alert
          tone="danger"
          title={
            problemMessage(failure, {}, 'Could not load the costs.') ?? 'Could not load the costs.'
          }
          onRetry={() => {
            void perDay.refetch();
            void grouped.refetch();
          }}
        />
      )}
      {report && (
        <div aria-busy={stale} className={`costs-body${stale ? ' costs-stale' : ''}`}>
          {report.total.runs === 0 ? (
            <EmptyState
              title="No runs in this range"
              hint={
                report.from === report.to
                  ? formatDay(report.from, true)
                  : `${formatDay(report.from, true)} - ${formatDay(report.to, true)}`
              }
            />
          ) : (
            <>
              <Totals total={report.total} />
              <section className="dash-card" aria-labelledby="costs-days">
                <h2 id="costs-days">Cost per day</h2>
                <CostsChart days={report.items} />
              </section>
              <section className="dash-card" aria-labelledby="costs-groups">
                <h2 id="costs-groups">Where it went</h2>
                <Tabs<CostsBy>
                  label="Group the costs"
                  tabs={TAB_ITEMS}
                  value={filter.by}
                  onChange={(by) => {
                    change({ ...filter, by });
                  }}
                >
                  <Groups filter={filter} query={grouped} boards={boards} />
                </Tabs>
              </section>
            </>
          )}
        </div>
      )}
    </div>
  );
}
