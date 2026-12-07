import { useQuery } from '@tanstack/react-query';
import { Link } from 'react-router';
import { usageQuery, type AccountStatus } from '../../features/accounts/queries';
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
    usage.reason === 'rate-limited'
  );
}

function hasNumbers(usage: Usage): boolean {
  return usage.available && Boolean(usage.fiveHour ?? usage.sevenDay);
}

// The first two letters of the words of the name: "Private Max" gives PM, "support" gives SU.
export function initials(name: string): string {
  const words = (name.split('@')[0] ?? '').match(/[\p{L}\p{N}]+/gu) ?? [];
  const letters =
    words.length > 1
      ? words.slice(0, 2).map((word) => Array.from(word)[0])
      : Array.from(words[0] ?? '').slice(0, 2);
  return letters.join('').toLocaleUpperCase();
}

function resetTime(resetsAt: number | null | undefined): string | null {
  if (resetsAt === null || resetsAt === undefined) return null;
  return new Date(resetsAt).toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' });
}

function windowText(label: string, window: Window): string {
  if (!window) return `${label} unknown`;
  const reset = resetTime(window.resetsAt);
  return `${label} ${String(window.percent)} %${reset === null ? '' : `, resets ${reset}`}`;
}

// What the ring says for people who cannot see it.
export function ringLabel(status: AccountStatus): string {
  const { usage } = status;
  if (!hasNumbers(usage)) return `${status.slug}: usage unavailable`;
  return `${status.slug}: ${windowText('5 hour window', usage.fiveHour)}; ${windowText('week', usage.sevenDay)}`;
}

function Arc({
  r,
  width,
  kind,
  window,
}: {
  r: number;
  width: number;
  kind: 'outer' | 'inner';
  window: Window;
}) {
  const percent = window?.percent ?? 0;
  const shown = Math.min(100, Math.max(0, percent));
  return (
    <>
      <circle className="usage-ring-track" cx={CENTER} cy={CENTER} r={r} strokeWidth={width} />
      {shown > 0 && (
        <circle
          className={`usage-ring-arc ${kind}${percent >= CRITICAL_PERCENT ? ' crit' : ''}`}
          cx={CENTER}
          cy={CENTER}
          r={r}
          strokeWidth={width}
          pathLength={100}
          strokeDasharray={`${String(shown)} 100`}
          transform={`rotate(-90 ${String(CENTER)} ${String(CENTER)})`}
        />
      )}
    </>
  );
}

// Two rings of an account: the 5 hour window outside, the week inside, the name in the middle.
function Ring({ status }: { status: AccountStatus }) {
  const { usage } = status;
  const known = hasNumbers(usage);
  return (
    <svg
      className={known ? 'usage-ring' : 'usage-ring empty'}
      viewBox={`0 0 ${String(SIZE)} ${String(SIZE)}`}
      aria-hidden="true"
      focusable="false"
    >
      <Arc {...OUTER} window={known ? usage.fiveHour : null} />
      <Arc {...INNER} window={known ? usage.sevenDay : null} />
      <text
        className="usage-ring-initials"
        x={CENTER}
        y={CENTER}
        textAnchor="middle"
        dominantBaseline="central"
      >
        {initials(status.slug)}
      </text>
    </svg>
  );
}

// The Claude usage in the foot of the sidebar; only the shell that shows it asks for the numbers.
export function UsageDock() {
  const statuses = useQuery(usageQuery());
  const shown = statuses.data?.enabled
    ? statuses.data.items.filter((status) => hasNumbers(status.usage) || passing(status.usage))
    : [];
  if (shown.length === 0) return null;
  return (
    <section className="usage-dock" aria-label="Claude usage">
      {shown.map((status) => {
        const label = ringLabel(status);
        return (
          <Tooltip key={status.accountId} label={label}>
            <Link className="usage-dock-link" to="/settings#accounts" aria-label={label}>
              <Ring status={status} />
            </Link>
          </Tooltip>
        );
      })}
    </section>
  );
}
