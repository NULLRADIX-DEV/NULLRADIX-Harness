import { Badge } from '../../shared/ui/Badge';
import { KIND_LABELS } from './filter';
import type { MemorySummary } from './queries';
import { sourceLabel } from './row';
import { Snippet } from './snippet';

// One entry of the list: what it is, where it applies and the start of its text or the hits.
export function MemoryRow({
  entry,
  scope,
  selected,
  onOpen,
}: {
  entry: MemorySummary;
  scope: string;
  selected: boolean;
  onOpen: (id: string) => void;
}) {
  return (
    <li>
      <button
        type="button"
        data-memory-id={entry.id}
        className={['mem-row-button', selected ? 'on' : '', entry.always ? 'always' : '']
          .filter(Boolean)
          .join(' ')}
        aria-current={selected ? 'true' : undefined}
        onClick={() => {
          onOpen(entry.id);
        }}
      >
        <span className="mem-row-head">
          <span className="mem-row-title">{entry.title}</span>
          <Badge size="sm">{KIND_LABELS[entry.kind]}</Badge>
          {entry.always && (
            <Badge size="sm" tone="accent" title="Goes into every run prompt of its scope">
              Always
            </Badge>
          )}
        </span>
        <span className="mem-row-meta">
          <span>{scope}</span>
          <span aria-hidden="true">&middot;</span>
          <span>{sourceLabel(entry)}</span>
          {entry.tags.map((tag) => (
            <span key={tag} className="tag">
              {tag}
            </span>
          ))}
        </span>
        <span className="mem-row-text">
          {entry.snippet == null ? entry.excerpt : <Snippet text={entry.snippet} />}
        </span>
      </button>
    </li>
  );
}
