import { Link } from 'react-router';
import { Snippet } from '../../shared/lib/snippet';
import { Badge } from '../../shared/ui/Badge';
import { STATUS_LABELS } from './filter';
import { FIELD_LABELS } from './messages';
import type { SearchHit } from './queries';
import { openTarget } from './target';

const WHEN = new Intl.DateTimeFormat(undefined, { dateStyle: 'medium', timeStyle: 'short' });

// What names a hit: the key of a ticket or question, the number of a note.
function hitName(hit: SearchHit): string {
  if (hit.kind === 'note')
    return hit.number === null || hit.number === undefined ? '' : `#${String(hit.number)}`;
  return hit.key ?? '';
}

// One hit: name, title and status, the text it was found in with its marks, and where it lives.
export function HitRow({
  hit,
  onOpenRun,
}: {
  hit: SearchHit;
  onOpenRun: (hit: SearchHit) => void;
}) {
  const target = openTarget(hit);
  const place = [hit.projectKey, hit.boardName].filter(
    (part) => part !== null && part !== undefined,
  );
  const content = (
    <>
      <span className="search-hit-head">
        <span className="search-hit-name mono">{hitName(hit)}</span>
        <span className="search-hit-title">{hit.title}</span>
        <Badge size="sm">{STATUS_LABELS[hit.status]}</Badge>
      </span>
      <span className="search-hit-text">
        <span className="search-hit-field">{FIELD_LABELS[hit.field]}</span>{' '}
        <Snippet text={hit.snippet} />
      </span>
      <span className="search-hit-meta muted">
        {place.length > 0 && <span>{place.join(' / ')}</span>}
        {hit.labels.map((label) => (
          <span key={label} className="tag">
            {label}
          </span>
        ))}
        <time dateTime={new Date(hit.at).toISOString()}>{WHEN.format(hit.at)}</time>
      </span>
    </>
  );
  return (
    <li>
      {target?.kind === 'go' && (
        <Link
          className="search-hit"
          to={target.to}
          {...(target.state ? { state: target.state } : {})}
        >
          {content}
        </Link>
      )}
      {target?.kind === 'run' && (
        <button
          type="button"
          className="search-hit"
          onClick={() => {
            onOpenRun(hit);
          }}
        >
          {content}
        </button>
      )}
      {target === null && <div className="search-hit">{content}</div>}
    </li>
  );
}
