import { Snippet, snippetParts } from '../../shared/lib/snippet';
import { Badge } from '../../shared/ui/Badge';
import { KIND_LABELS } from './filter';
import type { MemorySummary } from './queries';
import { rowText, sourceLabel } from './row';
import type { MemoryUsage } from './usage/queries';
import { usageBadge, usageText } from './usage/usage';

// One line per entry: title and muted summary, then kind, always and where it comes from.
export function MemoryRow({
  entry,
  selected,
  tabStop,
  showArea,
  usage,
  onOpen,
}: {
  entry: MemorySummary;
  selected: boolean;
  // the one row of the list Tab stops on; the arrow keys reach the others
  tabStop: boolean;
  // names the area of the entry, for a list that spans several
  showArea: boolean;
  // how often the entry was used; null when never, undefined while the counts are not known
  usage: MemoryUsage | null | undefined;
  onOpen: (id: string) => void;
}) {
  const { main, muted } = rowText(entry);
  // the hits of a search stand where the muted text would; a slug they replace goes in the tooltip
  const hits = entry.snippet ?? null;
  const shown =
    hits === null
      ? muted
      : snippetParts(hits)
          .map((part) => part.text)
          .join('');
  const tooltip = [main, shown, ...(hits !== null && main !== entry.title ? [entry.title] : [])]
    .filter((part) => part !== '')
    .join(' ');
  return (
    <li>
      <button
        type="button"
        data-memory-id={entry.id}
        tabIndex={tabStop ? 0 : -1}
        className={['mem-row-button', selected ? 'on' : '', entry.always ? 'always' : '']
          .filter(Boolean)
          .join(' ')}
        aria-current={selected ? 'true' : undefined}
        onClick={() => {
          onOpen(entry.id);
        }}
      >
        <span className="mem-row-text" title={tooltip}>
          <span className="mem-row-main">{main}</span>
          {(hits !== null || muted !== '') && (
            <>
              {' '}
              <span className="mem-row-muted">
                {hits === null ? muted : <Snippet text={hits} />}
              </span>
            </>
          )}
        </span>
        <span className="mem-row-side">
          {showArea && <span className="mem-row-area">{entry.projectKey ?? 'General'}</span>}
          {usage !== undefined && (
            <span className="mem-row-use" title={usageText(usage ?? undefined)}>
              {usage === null ? (
                usageBadge(undefined)
              ) : (
                <>
                  <span aria-hidden="true">{usageBadge(usage)}</span>
                  <span className="visually-hidden">{usageText(usage)}</span>
                </>
              )}
            </span>
          )}
          <Badge size="sm">{KIND_LABELS[entry.kind]}</Badge>
          {entry.always && (
            <Badge size="sm" tone="accent" title="Goes into every run prompt of its scope">
              Always
            </Badge>
          )}
          <span className="mem-row-source">{sourceLabel(entry)}</span>
        </span>
      </button>
    </li>
  );
}
