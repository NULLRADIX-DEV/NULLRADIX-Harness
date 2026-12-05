import { useQuery } from '@tanstack/react-query';
import { useEffect, useId, useMemo, useRef, useState, type KeyboardEvent } from 'react';
import { SEARCH_MAX } from '../graph/view';
import { cardsQuery } from '../tickets/queries';
import { dependentsOf } from './graphView';
import { pickerGroups, type PickerEntry, type PickerTarget } from './picker';
import { dependencyGraphQuery } from './queries';

export const NO_MATCH = 'No matching open ticket on this board.';

function optionId(list: string, key: string): string {
  return `${list}-${key}`;
}

// Search field with the open tickets of the board; tickets depending on this one are locked.
function PickerList({
  target,
  busy,
  onPick,
  onClose,
}: {
  target: PickerTarget;
  busy: boolean;
  onPick: (key: string) => void;
  onClose: (back: boolean) => void;
}) {
  const listId = useId();
  const [query, setQuery] = useState('');
  const [active, setActive] = useState<string | null>(null);
  const { key } = target;
  const board = useQuery(cardsQuery(target.boardId));
  // a ticket not yet created has no dependents to close a cycle with
  const graph = useQuery({
    ...dependencyGraphQuery(target.projectId, { kind: 'ticket', key: key ?? '' }, true),
    enabled: key !== null,
  });
  const dependents = useMemo(
    () =>
      key !== null && graph.data
        ? dependentsOf(key, [...graph.data.edges, ...graph.data.cycleEdges])
        : new Set<string>(),
    [graph.data, key],
  );
  const known = key === null || (graph.data !== undefined && !graph.isPlaceholderData);
  const ready = board.data !== undefined && known;
  const result = ready
    ? pickerGroups(target, board.data, dependents, query)
    : { groups: [], typed: null, more: 0 };
  const choices: PickerEntry[] = [
    ...(result.typed ? [result.typed] : []),
    ...result.groups.flatMap((group) => group.entries.filter((entry) => !entry.disabled)),
  ];
  const sections = [
    ...(result.typed ? [{ id: 'typed', title: 'By key', entries: [result.typed] }] : []),
    ...result.groups.map((group) => ({
      id: group.column,
      title: group.title,
      entries: group.entries,
    })),
  ];
  const current = choices.find((entry) => entry.key === active) ?? choices[0];

  function onKeyDown(event: KeyboardEvent<HTMLInputElement>) {
    if (event.key === 'Escape') {
      // the panel stays open; only the list closes
      event.preventDefault();
      event.stopPropagation();
      onClose(true);
    } else if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
      event.preventDefault();
      if (choices.length === 0) return;
      const at = current ? choices.indexOf(current) : -1;
      const step = event.key === 'ArrowDown' ? 1 : choices.length - 1;
      setActive(choices[(at + step) % choices.length]?.key ?? null);
    } else if (event.key === 'Enter') {
      event.preventDefault();
      if (current && !busy) onPick(current.key);
    }
  }

  const failed = board.status === 'error' || (key !== null && graph.status === 'error');
  return (
    <div className="dep-picker">
      <input
        className="dep-picker-input"
        maxLength={SEARCH_MAX}
        role="combobox"
        aria-label="Find a dependency"
        aria-expanded="true"
        aria-controls={listId}
        aria-autocomplete="list"
        aria-activedescendant={current ? optionId(listId, current.key) : undefined}
        placeholder="Key or title"
        autoFocus
        value={query}
        onChange={(event) => {
          setQuery(event.target.value);
          setActive(null);
        }}
        onKeyDown={onKeyDown}
        onBlur={(event) => {
          if (!event.currentTarget.parentElement?.contains(event.relatedTarget)) onClose(false);
        }}
      />
      <div
        id={listId}
        role="listbox"
        aria-label="Open tickets"
        className="dep-picker-list dep-menu"
      >
        {failed && <p className="form-error">Could not load the tickets.</p>}
        {!ready && !failed && <p className="muted">Loading tickets...</p>}
        {ready && sections.length === 0 && <p className="muted">{NO_MATCH}</p>}
        {sections.map((group) => (
          <div key={group.id} role="group" aria-label={group.title}>
            <div className="dep-picker-group" aria-hidden="true">
              {group.title}
            </div>
            {group.entries.map((entry) => (
              <div
                key={entry.key}
                id={optionId(listId, entry.key)}
                role="option"
                aria-selected={entry.key === current?.key}
                aria-disabled={entry.disabled || busy}
                title={entry.reason ?? undefined}
                className={
                  entry.key === current?.key
                    ? 'dep-picker-option dep-option is-active'
                    : 'dep-picker-option dep-option'
                }
                onMouseDown={(event) => {
                  // keeps the focus in the field
                  event.preventDefault();
                }}
                onClick={() => {
                  if (!entry.disabled && !busy) onPick(entry.key);
                }}
              >
                <span className="card-id">{entry.key}</span>
                <span>{entry.title}</span>
                {entry.reason && <span className="muted dep-picker-reason"> - {entry.reason}</span>}
              </div>
            ))}
          </div>
        ))}
        {result.more > 0 && (
          <p className="muted">
            {result.more} more; type more of the key or title to narrow the list.
          </p>
        )}
      </div>
    </div>
  );
}

// Adds a dependency; the daemon still refuses self and cycle edges with its own rule.
export function DependencyPicker({
  target,
  busy,
  onAdd,
}: {
  target: PickerTarget;
  busy: boolean;
  onAdd: (key: string) => Promise<boolean>;
}) {
  const [open, setOpen] = useState(false);
  const toggle = useRef<HTMLButtonElement>(null);
  const refocus = useRef(false);

  // Escape and a pick give the focus back to the button; a click elsewhere keeps it there
  useEffect(() => {
    if (open || !refocus.current) return;
    refocus.current = false;
    toggle.current?.focus();
  }, [open]);

  function close(back: boolean) {
    refocus.current = back;
    setOpen(false);
  }

  if (!open) {
    return (
      <button
        ref={toggle}
        type="button"
        className="tag dep-add"
        disabled={busy}
        onClick={() => {
          setOpen(true);
        }}
      >
        + Dependency
      </button>
    );
  }
  return (
    <PickerList
      target={target}
      busy={busy}
      onClose={close}
      onPick={(key) => {
        void onAdd(key).then((added) => {
          if (added) close(true);
        });
      }}
    />
  );
}
