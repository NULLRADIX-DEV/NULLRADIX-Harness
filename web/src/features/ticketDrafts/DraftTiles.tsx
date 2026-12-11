import { useRef, type KeyboardEvent } from 'react';
import { Badge } from '../../shared/ui/Badge';
import { afterText, firstCriterion, hasTitle, linesText, type DraftRow } from './draftModel';

function Tile({
  row,
  number,
  selected,
  flagged,
  onSelect,
}: {
  row: DraftRow;
  number: number;
  selected: boolean;
  // true when the draft needs a fix the person has not made yet
  flagged: boolean;
  onSelect: () => void;
}) {
  const titled = hasTitle(row);
  const criterion = firstCriterion(row.acceptance);
  return (
    <li className="draft-tile" data-selected={selected ? 'true' : undefined}>
      <button
        type="button"
        className="draft-tile-button"
        data-tile=""
        data-invalid={flagged || !titled ? 'true' : undefined}
        tabIndex={selected ? 0 : -1}
        aria-current={selected ? 'true' : undefined}
        onClick={onSelect}
      >
        <span className="draft-number">#{number}</span>
        <span className="draft-main">
          {titled ? (
            <strong className="draft-title">{row.title}</strong>
          ) : (
            <strong className="draft-title muted">Untitled</strong>
          )}
          {criterion !== '' && <span className="muted draft-criterion">{criterion}</span>}
          {row.source !== undefined && (
            <span className="muted draft-source">
              <span>{linesText(row.source)}</span>
              {row.source.heading != null && row.source.heading !== '' && (
                <span className="draft-source-heading">{row.source.heading}</span>
              )}
            </span>
          )}
          {(row.dependsOn.length > 0 || row.labels.length > 0) && (
            <span className="draft-meta">
              {row.dependsOn.length > 0 && (
                <span className="muted">{afterText(row.dependsOn)}</span>
              )}
              {row.labels.map((label) => (
                <Badge key={label} size="sm">
                  {label}
                </Badge>
              ))}
            </span>
          )}
          {!titled && (
            <Badge tone="danger" size="sm">
              Needs a title
            </Badge>
          )}
          {titled && flagged && (
            <Badge tone="danger" size="sm">
              Needs a fix
            </Badge>
          )}
        </span>
      </button>
    </li>
  );
}

// One tile per draft; the arrow keys, Home and End move the selection and the focus.
export function DraftTiles({
  rows,
  selected,
  flagged,
  onSelect,
}: {
  rows: readonly DraftRow[];
  selected: number;
  flagged: (index: number) => boolean;
  onSelect: (index: number) => void;
}) {
  const list = useRef<HTMLUListElement>(null);

  function onKeyDown(event: KeyboardEvent<HTMLUListElement>) {
    const target = {
      ArrowDown: selected + 1,
      ArrowUp: selected - 1,
      Home: 0,
      End: rows.length - 1,
    }[event.key];
    if (target === undefined) return;
    event.preventDefault();
    const next = Math.min(Math.max(target, 0), rows.length - 1);
    onSelect(next);
    list.current?.querySelectorAll<HTMLElement>('[data-tile]')[next]?.focus();
  }

  return (
    <ul ref={list} className="draft-list" aria-label="Tickets" onKeyDown={onKeyDown}>
      {rows.map((row, index) => (
        <Tile
          key={row.id}
          row={row}
          number={index + 1}
          selected={index === selected}
          flagged={flagged(index)}
          onSelect={() => {
            onSelect(index);
          }}
        />
      ))}
    </ul>
  );
}
