import {
  useEffect,
  useEffectEvent,
  useId,
  useMemo,
  useRef,
  useState,
  type KeyboardEvent,
} from 'react';
import { Badge } from '../../shared/ui/Badge';
import { PlainButton } from '../../shared/ui/Button';
import { CloseIcon, SearchIcon } from '../../shared/ui/icons';
import { PRIORITIES, PRIORITY_LABELS } from '../tickets/labels';
import type { Priority, TicketCard } from '../tickets/queries';
import { useShortcut } from '../palette/shortcuts';
import { choicesOf, isFiltering, NO_FILTER, type BoardFilter } from './boardFilter';

export const FILTER_DEBOUNCE_MS = 120;

interface Choice {
  value: string;
  label: string;
}

function MultiFilter({
  name,
  choices,
  selected,
  onChange,
}: {
  name: string;
  choices: readonly Choice[];
  selected: readonly string[];
  onChange: (values: string[]) => void;
}) {
  const [open, setOpen] = useState(false);
  const root = useRef<HTMLDivElement>(null);
  const trigger = useRef<HTMLButtonElement>(null);
  const listId = useId();
  useEffect(() => {
    if (!open) return undefined;
    function outside(event: PointerEvent) {
      if (event.target instanceof Node && !root.current?.contains(event.target)) setOpen(false);
    }
    document.addEventListener('pointerdown', outside);
    return () => {
      document.removeEventListener('pointerdown', outside);
    };
  }, [open]);
  // a value set by link stays listed even when no ticket carries it now
  const known = new Set(choices.map((choice) => choice.value));
  const all = [
    ...choices,
    ...selected.filter((value) => !known.has(value)).map((value) => ({ value, label: value })),
  ];
  function onKeyDown(event: KeyboardEvent<HTMLDivElement>) {
    if (open && event.key === 'Escape') {
      event.stopPropagation();
      setOpen(false);
      trigger.current?.focus();
    }
  }
  return (
    <div ref={root} className="db-filter-multi" onKeyDown={onKeyDown}>
      <button
        ref={trigger}
        type="button"
        className="db-filter-trigger"
        aria-expanded={open}
        aria-controls={open ? listId : undefined}
        onClick={() => {
          setOpen(!open);
        }}
      >
        {name}
        {selected.length > 0 && (
          <Badge tone="accent" size="sm">
            {selected.length}
          </Badge>
        )}
      </button>
      {open && (
        <div id={listId} className="db-filter-list" role="group" aria-label={`${name} filter`}>
          {all.length === 0 && <p className="db-filter-none">None yet</p>}
          {all.map((choice) => (
            <label key={choice.value} className="db-filter-option">
              <input
                type="checkbox"
                checked={selected.includes(choice.value)}
                onChange={(event) => {
                  onChange(
                    event.target.checked
                      ? [...selected, choice.value]
                      : selected.filter((value) => value !== choice.value),
                  );
                }}
              />
              <span>{choice.label}</span>
            </label>
          ))}
        </div>
      )}
    </div>
  );
}

function Chips({
  kind,
  values,
  show,
  onRemove,
}: {
  kind: string;
  values: readonly string[];
  show?: (value: string) => string;
  onRemove: (value: string) => void;
}) {
  return values.map((value) => {
    const label = `${kind}: ${show?.(value) ?? value}`;
    return (
      <li key={`${kind}-${value}`} className="db-filter-chip">
        {label}
        <button
          type="button"
          aria-label={`Remove ${label}`}
          onClick={() => {
            onRemove(value);
          }}
        >
          <CloseIcon />
        </button>
      </li>
    );
  });
}

// The text box, the multi filters and the active filters as chips; the URL holds the state.
export function BoardFilterBar({
  filter,
  cards,
  onChange,
}: {
  filter: BoardFilter;
  cards: readonly TicketCard[] | undefined;
  onChange: (filter: BoardFilter) => void;
}) {
  const input = useRef<HTMLInputElement>(null);
  const [text, setText] = useState(filter.q);
  const [sent, setSent] = useState(filter.q);
  const [seen, setSeen] = useState(filter.q);
  // a query that changed from outside, such as Clear or a link, replaces what is typed
  if (filter.q !== seen) {
    setSeen(filter.q);
    if (filter.q !== sent) {
      setSent(filter.q);
      setText(filter.q);
    }
  }
  const send = useEffectEvent((q: string) => {
    setSent(q);
    onChange({ ...filter, q });
  });
  useEffect(() => {
    if (text === sent) return undefined;
    const timer = window.setTimeout(() => {
      send(text);
    }, FILTER_DEBOUNCE_MS);
    return () => {
      window.clearTimeout(timer);
    };
  }, [text, sent]);
  useShortcut({
    keys: 'f',
    label: 'Filter tickets',
    group: 'General',
    run: () => {
      input.current?.focus();
      input.current?.select();
    },
  });
  const choices = useMemo(() => choicesOf(cards ?? []), [cards]);
  const labelChoices = choices.labels.map((value) => ({ value, label: value }));
  const assigneeChoices = choices.assignees.map((value) => ({ value, label: value }));
  const priorityChoices = PRIORITIES.map((value) => ({ value, label: PRIORITY_LABELS[value] }));
  const chips =
    filter.labels.length > 0 || filter.priorities.length > 0 || filter.assignees.length > 0;
  return (
    <div className="db-filter" role="search" aria-label="Board filter">
      <div className="db-filter-row">
        <label className="db-filter-text">
          <SearchIcon />
          <input
            ref={input}
            type="search"
            aria-label="Filter tickets"
            placeholder="Filter tickets"
            value={text}
            onChange={(event) => {
              setText(event.target.value);
            }}
            onKeyDown={(event) => {
              if (event.key === 'Escape' && text !== '') {
                event.stopPropagation();
                setText('');
              }
            }}
          />
        </label>
        <MultiFilter
          name="Label"
          choices={labelChoices}
          selected={filter.labels}
          onChange={(labels) => {
            onChange({ ...filter, labels });
          }}
        />
        <MultiFilter
          name="Priority"
          choices={priorityChoices}
          selected={filter.priorities}
          onChange={(priorities) => {
            onChange({ ...filter, priorities });
          }}
        />
        <MultiFilter
          name="Assignee"
          choices={assigneeChoices}
          selected={filter.assignees}
          onChange={(assignees) => {
            onChange({ ...filter, assignees });
          }}
        />
        {(isFiltering(filter) || text !== '') && (
          <PlainButton
            variant="ghost"
            onClick={() => {
              setText('');
              onChange(NO_FILTER);
            }}
          >
            Clear
          </PlainButton>
        )}
      </div>
      {chips && (
        <ul className="db-filter-chips" aria-label="Active filters">
          <Chips
            kind="Label"
            values={filter.labels}
            onRemove={(value) => {
              onChange({ ...filter, labels: filter.labels.filter((other) => other !== value) });
            }}
          />
          <Chips
            kind="Priority"
            values={filter.priorities}
            show={(value) => PRIORITY_LABELS[value as Priority]}
            onRemove={(value) => {
              onChange({
                ...filter,
                priorities: filter.priorities.filter((other) => other !== value),
              });
            }}
          />
          <Chips
            kind="Assignee"
            values={filter.assignees}
            onRemove={(value) => {
              onChange({
                ...filter,
                assignees: filter.assignees.filter((other) => other !== value),
              });
            }}
          />
        </ul>
      )}
    </div>
  );
}
