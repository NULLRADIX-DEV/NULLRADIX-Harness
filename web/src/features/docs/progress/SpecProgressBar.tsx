import { detailText, progressText, type Counts } from './progress';
import './progress.css';

// The groups of a spec in the order they are drawn, with the status colour of each.
const PARTS = [
  { key: 'done', status: 'done' },
  { key: 'blocked', status: 'blocked' },
  { key: 'waiting', status: 'waiting' },
  { key: 'inProgress', status: 'in-progress' },
  { key: 'open', status: 'backlog' },
] as const;

// A circle whose stroke is as wide as its diameter fills the disc, so a dash is a slice.
const RADIUS = 3.5;
const CIRCUMFERENCE = 2 * Math.PI * RADIUS;

// A small pie of a document's tickets, the size of a file icon; the text is in the tooltip.
export function SpecProgressPie({ counts }: { counts: Counts }) {
  let offset = 0;
  return (
    <svg className="spec-pie" width="16" height="16" viewBox="0 0 16 16" aria-hidden="true">
      <title>{progressText(counts)}</title>
      <circle className="spec-pie-ground" cx="8" cy="8" r="7" />
      <g transform="rotate(-90 8 8)">
        {counts.total > 0 &&
          PARTS.filter((part) => counts[part.key] > 0).map((part) => {
            const length = (counts[part.key] / counts.total) * CIRCUMFERENCE;
            const slice = (
              <circle
                key={part.key}
                className="spec-pie-part"
                data-status={part.status}
                data-part={part.key}
                cx="8"
                cy="8"
                r={RADIUS}
                strokeWidth={RADIUS * 2}
                strokeDasharray={`${String(length)} ${String(CIRCUMFERENCE)}`}
                strokeDashoffset={-offset}
              />
            );
            offset += length;
            return slice;
          })}
      </g>
    </svg>
  );
}

// The tickets of a spec as one bar in the status colours, with the counts as text.
export function SpecProgressBar({ counts }: { counts: Counts }) {
  return (
    <div className="spec-progress">
      <div className="spec-progress-bar" aria-hidden="true">
        {counts.total > 0 &&
          PARTS.filter((part) => counts[part.key] > 0).map((part) => (
            <span
              key={part.key}
              data-status={part.status}
              data-part={part.key}
              style={{ width: `${String((counts[part.key] / counts.total) * 100)}%` }}
            />
          ))}
      </div>
      <span className="spec-progress-text">{detailText(counts)}</span>
    </div>
  );
}
