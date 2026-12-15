import { useQuery } from '@tanstack/react-query';
import { Link } from 'react-router';
import {
  accountsQuery,
  usageQuery,
  type Account,
  type AccountStatus,
} from '../../features/accounts/queries';
import { initials, reachedLimit, resetTime } from '../../features/accounts/usageRing';
import { Tooltip } from '../../shared/ui/Tooltip';
import './usageDock.css';

type Usage = AccountStatus['usage'];
type Window = Usage['fiveHour'];

// From this share of a window the ring turns critical.
export const CRITICAL_PERCENT = 85;
const SIZE = 52;
const CENTER = SIZE / 2;
const OUTER = { r: 22, width: 5, kind: 'outer' } as const;
const INNER = { r: 14, width: 4, kind: 'inner' } as const;

// Reasons that pass by themselves: the account then shows an empty ring, any other reason hides it.
function passing(usage: Usage): boolean {
  return (
    usage.reason === 'request-failed' ||
    usage.reason === 'token-expired' ||
    usage.reason === 'rate-limited' ||
    usage.reason === 'no-data'
  );
}

function hasNumbers(usage: Usage): boolean {
  return usage.available && Boolean(usage.fiveHour ?? usage.sevenDay);
}

// The limits of an account, as the accounts page keeps them; unknown until that list is there.
interface Limits {
  fiveHour: number | null;
  week: number | null;
}

function limitsOf(account: Account | undefined): Limits {
  return { fiveHour: account?.limitFiveHour ?? null, week: account?.limitWeek ?? null };
}

function windowText(label: string, window: Window, limit: number | null): string {
  if (!window) return `${label} unknown`;
  const reset = resetTime(window.resetsAt);
  const over = reachedLimit(window.percent, limit) ? `, over its limit of ${String(limit)} %` : '';
  return `${label} ${String(window.percent)} %${over}${reset === null ? '' : `, resets ${reset}`}`;
}

// What the ring says for people who cannot see it.
export function ringLabel(status: AccountStatus, limits: Limits = limitsOf(undefined)): string {
  const { usage } = status;
  if (!hasNumbers(usage)) return `${status.slug}: usage unavailable`;
  return `${status.slug}: ${windowText('5 hour window', usage.fiveHour, limits.fiveHour)}; ${windowText('week', usage.sevenDay, limits.week)}`;
}

function Arc({
  r,
  width,
  kind,
  window,
  limit,
}: {
  r: number;
  width: number;
  kind: 'outer' | 'inner';
  window: Window;
  limit: number | null;
}) {
  const percent = window?.percent ?? 0;
  const shown = Math.min(100, Math.max(0, percent));
  // Over its limit the arc turns orange as on the accounts page, else critical red from 85 percent.
  const tone = reachedLimit(percent, limit) ? ' over' : percent >= CRITICAL_PERCENT ? ' crit' : '';
  const ticked = limit !== null && limit > 0 && limit <= 100;
  return (
    <>
      <circle className="usage-ring-track" cx={CENTER} cy={CENTER} r={r} strokeWidth={width} />
      {shown > 0 && (
        <circle
          className={`usage-ring-arc ${kind}${tone}`}
          cx={CENTER}
          cy={CENTER}
          r={r}
          strokeWidth={width}
          pathLength={100}
          strokeDasharray={`${String(shown)} 100`}
          transform={`rotate(-90 ${String(CENTER)} ${String(CENTER)})`}
        />
      )}
      {ticked && (
        <line
          className="usage-ring-limit"
          x1={CENTER}
          x2={CENTER}
          y1={CENTER - r - width / 2 - 1}
          y2={CENTER - r + width / 2 + 1}
          transform={`rotate(${String(limit * 3.6)} ${String(CENTER)} ${String(CENTER)})`}
        />
      )}
    </>
  );
}

// Two rings of an account: the 5 hour window outside, the week inside, the name in the middle.
function Ring({ status, name, limits }: { status: AccountStatus; name: string; limits: Limits }) {
  const { usage } = status;
  const known = hasNumbers(usage);
  return (
    <svg
      className={known ? 'usage-ring' : 'usage-ring empty'}
      viewBox={`0 0 ${String(SIZE)} ${String(SIZE)}`}
      aria-hidden="true"
      focusable="false"
    >
      <Arc
        {...OUTER}
        window={known ? usage.fiveHour : null}
        limit={known ? limits.fiveHour : null}
      />
      <Arc {...INNER} window={known ? usage.sevenDay : null} limit={known ? limits.week : null} />
      <text
        className="usage-ring-initials"
        x={CENTER}
        y={CENTER}
        textAnchor="middle"
        dominantBaseline="central"
      >
        {initials(name)}
      </text>
    </svg>
  );
}

// The Claude usage in the foot of the sidebar; only the shell that shows it asks for the numbers.
export function UsageDock() {
  // The dock can mount again with the usage switched on after it said "off" a moment ago.
  const statuses = useQuery({ ...usageQuery(), refetchOnMount: 'always' });
  const enabled = statuses.data?.enabled === true;
  // The names and limits come from the accounts list; until it is there the slug stands in.
  const accounts = useQuery({ ...accountsQuery(), enabled });
  const shown = enabled
    ? (statuses.data?.items ?? []).filter(
        (status) => hasNumbers(status.usage) || passing(status.usage),
      )
    : [];
  if (shown.length === 0) return null;
  return (
    <section className="usage-dock" aria-label="Claude usage">
      {shown.map((status) => {
        const account = accounts.data?.items.find((item) => item.id === status.accountId);
        const limits = limitsOf(account);
        const label = ringLabel(status, limits);
        return (
          <Tooltip key={status.accountId} label={label}>
            <Link className="usage-dock-link" to="/settings#accounts" aria-label={label}>
              <Ring status={status} name={account?.name ?? status.slug} limits={limits} />
            </Link>
          </Tooltip>
        );
      })}
    </section>
  );
}
