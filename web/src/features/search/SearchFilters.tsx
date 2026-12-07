import { useId } from 'react';
import { useTyped } from '../../shared/lib/useTyped';
import { PlainButton } from '../../shared/ui/Button';
import { Select } from '../../shared/ui/Select';
import type { Board } from '../boards/queries';
import type { Project } from '../projects/queries';
import {
  KIND_LABELS,
  NO_FILTER,
  SINCE_LABELS,
  STATUS_GROUPS,
  STATUS_LABELS,
  isFiltering,
  sameKey,
  type SearchFilter,
} from './filter';
import { KINDS, SINCE_VALUES, type SearchKind, type SearchStatus } from './queries';

function toggled<T>(values: readonly T[], value: T): T[] {
  return values.includes(value) ? values.filter((each) => each !== value) : [...values, value];
}

function Chip({ label, on, onToggle }: { label: string; on: boolean; onToggle: () => void }) {
  return (
    <button type="button" className="search-chip" aria-pressed={on} onClick={onToggle}>
      {label}
    </button>
  );
}

// Kinds, project, board, statuses, labels and time; every change goes to the address.
export function SearchFilters({
  filter,
  projects,
  boards,
  onChange,
}: {
  filter: SearchFilter;
  projects: readonly Project[];
  boards: readonly Board[];
  onChange: (filter: SearchFilter) => void;
}) {
  const id = useId();
  const [label, setLabel] = useTyped(filter.label, (next) => {
    onChange({ ...filter, label: next });
  });
  const project = projects.find((candidate) => sameKey(candidate.key, filter.project));
  const boardOptions = boards
    .filter((board) => project === undefined || board.projectId === project.id)
    .map((board) => ({
      value: board.id,
      label: project === undefined ? `${board.projectKey} ${board.name}` : board.name,
    }));
  const kinds = filter.kinds.length === 0 ? KINDS : filter.kinds;

  function toggleKind(kind: SearchKind) {
    const next = toggled(kinds, kind);
    // none selected would mean every kind, so the last one stays
    if (next.length === 0) return;
    onChange({ ...filter, kinds: KINDS.filter((each) => next.includes(each)) });
  }

  function toggleStatus(status: SearchStatus) {
    onChange({ ...filter, status: toggled(filter.status, status) });
  }

  return (
    <div className="search-filters" role="group" aria-label="Filters">
      <div className="search-filter-row" role="group" aria-label="Kinds">
        {KINDS.map((kind) => (
          <Chip
            key={kind}
            label={KIND_LABELS[kind]}
            on={kinds.includes(kind)}
            onToggle={() => {
              toggleKind(kind);
            }}
          />
        ))}
      </div>
      <div className="search-filter-row">
        <Select
          aria-label="Project"
          value={filter.project}
          options={[
            { value: '', label: 'Project: all' },
            ...projects.map((each) => ({ value: each.key, label: `${each.key} ${each.name}` })),
          ]}
          onChange={(key) => {
            // a board belongs to one project
            onChange({ ...filter, project: key, board: '' });
          }}
        />
        <Select
          aria-label="Board"
          value={filter.board}
          options={[{ value: '', label: 'Board: all' }, ...boardOptions]}
          onChange={(board) => {
            onChange({ ...filter, board });
          }}
        />
        <label className="search-labels">
          <span className="visually-hidden">Labels</span>
          <input
            type="text"
            autoComplete="off"
            placeholder="Labels, comma separated"
            value={label}
            onChange={(event) => {
              setLabel(event.target.value);
            }}
          />
        </label>
      </div>
      <div className="search-filter-row">
        <Select
          aria-label="Time"
          value={filter.since}
          options={[
            { value: '', label: 'Any time' },
            ...SINCE_VALUES.map((value) => ({ value, label: SINCE_LABELS[value] })),
          ]}
          onChange={(value) => {
            const since = SINCE_VALUES.find((each) => each === value) ?? '';
            // a preset replaces a range
            onChange({ ...filter, since, from: '', to: '' });
          }}
        />
        <label className="search-date">
          <span>From</span>
          <input
            type="date"
            value={filter.from}
            max={filter.to === '' ? undefined : filter.to}
            onChange={(event) => {
              onChange({ ...filter, from: event.target.value, since: '' });
            }}
          />
        </label>
        <label className="search-date">
          <span>To</span>
          <input
            type="date"
            value={filter.to}
            min={filter.from === '' ? undefined : filter.from}
            onChange={(event) => {
              onChange({ ...filter, to: event.target.value, since: '' });
            }}
          />
        </label>
        {isFiltering(filter) && (
          <PlainButton
            variant="ghost"
            onClick={() => {
              onChange({ ...NO_FILTER, q: filter.q });
            }}
          >
            Clear filters
          </PlainButton>
        )}
      </div>
      {STATUS_GROUPS.map((group, at) => (
        <div
          key={group.label}
          className="search-filter-row"
          role="group"
          aria-labelledby={`${id}-${String(at)}`}
        >
          <span id={`${id}-${String(at)}`} className="search-filter-label muted">
            {group.label} status
          </span>
          {group.values.map((status) => (
            <Chip
              key={status}
              label={STATUS_LABELS[status]}
              on={filter.status.includes(status)}
              onToggle={() => {
                toggleStatus(status);
              }}
            />
          ))}
        </div>
      ))}
    </div>
  );
}
