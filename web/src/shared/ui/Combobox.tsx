import {
  useId,
  useLayoutEffect,
  useRef,
  useState,
  type CSSProperties,
  type KeyboardEvent,
  type SyntheticEvent,
} from 'react';
import './combobox.css';

// Options the list shows at most; typing narrows the rest down.
export const MAX_SHOWN = 100;

// Gap to the field and to the window edge, and the tallest list in pixels.
const GAP = 4;
const EDGE = 8;
const MAX_HEIGHT = 240;

export interface OptionGroup {
  label: string;
  options: readonly string[];
}

export interface ComboboxProps {
  value: string;
  onChange: (text: string) => void;
  // Known values, none while loading; anything else can still be typed and is listed as new.
  options: readonly string[] | undefined;
  // Shown after an option and searched as well, such as the title of a ticket key.
  hints?: ReadonlyMap<string, string> | undefined;
  // Options listed together under a heading, in the order of the groups.
  groups?: readonly OptionGroup[] | undefined;
  // Set for a field holding a list; suggestions complete its last entry while the caret is in it.
  separator?: string;
  // Takes a picked option instead of the field; the field keeps what was typed.
  onChoose?: (option: string) => void;
  // Shown while the list is open, such as when the known values could not be loaded.
  problem?: string | undefined;
  // Off for keys and model names, where an unknown entry names nothing new.
  marksNew?: boolean;
  id?: string;
  className?: string;
  placeholder?: string;
  maxLength?: number;
  readOnly?: boolean;
  title?: string | undefined;
  'aria-label'?: string;
  'aria-labelledby'?: string;
  'aria-describedby'?: string | undefined;
  'aria-invalid'?: true | undefined;
  onBlur?: () => void;
  // Gets every key the open list does not use.
  onKeyDown?: (event: KeyboardEvent<HTMLInputElement>) => void;
}

interface Parts {
  done: string[];
  term: string;
}

function parts(value: string, separator: string | undefined): Parts {
  if (separator === undefined) return { done: [], term: value.trim() };
  const entries = value.split(separator).map((entry) => entry.trim());
  const term = entries.pop() ?? '';
  return { done: entries.filter((entry) => entry !== ''), term };
}

export interface Suggestions {
  matches: string[];
  // Entries no known value is, each once in the order typed; a term some value starts with is not.
  fresh: string[];
}

// Known values holding the typed entry or its hint, starting ones first, taken entries left out.
export function suggest(
  options: readonly string[],
  value: string,
  separator?: string,
  hints?: ReadonlyMap<string, string>,
): Suggestions {
  const { done, term } = parts(value, separator);
  const needle = term.toLowerCase();
  const known = new Set(options);
  const taken = new Set(done);
  const starting: string[] = [];
  const holding: string[] = [];
  for (const option of known) {
    if (taken.has(option)) continue;
    const lower = option.toLowerCase();
    if (lower.startsWith(needle)) starting.push(option);
    else if (lower.includes(needle) || (hints?.get(option) ?? '').toLowerCase().includes(needle))
      holding.push(option);
  }
  const begun = [...known].some((option) => option.toLowerCase().startsWith(needle));
  const typed = term === '' || begun ? done : [...done, term];
  const fresh = [...new Set(typed)].filter((entry) => !known.has(entry));
  return { matches: [...starting, ...holding], fresh };
}

interface Section {
  label: string | null;
  items: string[];
}

// Each group stays together, all of them where the first grouped option would be.
function sections(items: string[], groups: readonly OptionGroup[]): Section[] {
  const grouped = groups
    .map((group) => ({
      label: group.label,
      items: items.filter((item) => group.options.includes(item)),
    }))
    .filter((group) => group.items.length > 0);
  const inGroup = new Set(grouped.flatMap((group) => group.items));
  const first = items.findIndex((item) => inGroup.has(item));
  if (first < 0) return [{ label: null, items }];
  return [
    { label: null, items: items.slice(0, first) },
    ...grouped,
    { label: null, items: items.slice(first).filter((item) => !inGroup.has(item)) },
  ];
}

// The field with `option` as its last entry; what comes before it stays as typed.
function chosen(value: string, option: string, separator: string | undefined): string {
  if (separator === undefined) return option;
  const spaced = separator.trim() !== '';
  const joint = spaced ? `${separator} ` : separator;
  const cut = value.lastIndexOf(separator);
  const kept = cut < 0 ? '' : value.slice(0, cut + separator.length);
  const before = spaced && kept !== '' ? `${kept.trimEnd()} ` : kept;
  return `${before}${option}${joint}`;
}

// Text field with a list of known values to pick from, after the ARIA combobox pattern.
export function Combobox({
  value,
  onChange,
  options,
  hints,
  groups,
  separator,
  onChoose,
  problem,
  marksNew = true,
  id,
  className,
  placeholder,
  maxLength,
  readOnly = false,
  title,
  onBlur,
  onKeyDown,
  ...aria
}: ComboboxProps) {
  const own = useId();
  const inputId = id ?? own;
  const listId = `${inputId}-list`;
  const newId = `${inputId}-new`;
  const listRef = useRef<HTMLUListElement>(null);
  const fieldRef = useRef<HTMLDivElement>(null);
  const [place, setPlace] = useState<CSSProperties>({});
  const [open, setOpen] = useState(false);
  const [focused, setFocused] = useState(false);
  const [active, setActive] = useState(-1);
  const [caret, setCaret] = useState<number | null>(null);
  const [edited, setEdited] = useState(false);
  // a single value picked before would filter the list down to itself, so all of it is listed
  const whole = !edited && separator === undefined && (options?.includes(value) ?? false);
  const { matches, fresh } = suggest(options ?? [], whole ? '' : value, separator, hints);
  const capped = matches.slice(0, MAX_SHOWN);
  if (whole && !capped.includes(value)) capped.splice(-1, 1, value);
  const shown = sections(capped, groups ?? []);
  const items = shown.flatMap((section) => section.items);
  const inLast = separator === undefined || caret === null || caret > value.lastIndexOf(separator);
  const marked =
    marksNew && fresh.length > 0 && options !== undefined && problem === undefined && !readOnly;
  const described = [aria['aria-describedby'], marked ? newId : undefined].filter(Boolean);
  const showing = open && !readOnly && inLast;
  const expanded = showing && items.length > 0;
  const noticed = showing && problem !== undefined;
  const picked = active >= 0 && active < items.length ? active : whole ? items.indexOf(value) : -1;
  const current = expanded ? picked : -1;
  const optionId = (at: number) => `${listId}-${String(at)}`;

  useLayoutEffect(() => {
    const list = listRef.current;
    const option = current >= 0 ? document.getElementById(`${listId}-${String(current)}`) : null;
    if (!list || !option) return;
    // the first of a group brings its heading along
    const group = option.closest<HTMLElement>('li[role="group"]');
    const lead = group?.querySelector('[role="option"]') === option ? group : option;
    if (lead.offsetTop < list.scrollTop) list.scrollTop = lead.offsetTop;
    const bottom = option.offsetTop + option.offsetHeight;
    if (bottom > list.scrollTop + list.clientHeight) list.scrollTop = bottom - list.clientHeight;
  }, [current, place, listId]);

  // The list stays inside the window: above the field when there is more room there.
  useLayoutEffect(() => {
    if (!expanded) return;
    function reposition() {
      const list = listRef.current;
      const field = fieldRef.current;
      if (!list || !field) return;
      const rect = field.getBoundingClientRect();
      const below = window.innerHeight - rect.bottom - GAP - EDGE;
      const above = rect.top - GAP - EDGE;
      const upward = Math.min(list.scrollHeight + 2, MAX_HEIGHT) > below && above > below;
      const next: CSSProperties = {
        maxHeight: Math.max(0, Math.min(MAX_HEIGHT, upward ? above : below)),
        ...(upward ? { top: 'auto', bottom: '100%', margin: `0 0 ${String(GAP)}px` } : {}),
      };
      // An unchanged place keeps the state, so a page scroll does not re-scroll the list.
      setPlace((last) =>
        last.maxHeight === next.maxHeight && last.bottom === next.bottom ? last : next,
      );
    }
    function follow(event: Event) {
      if (event.target !== listRef.current) reposition();
    }
    reposition();
    window.addEventListener('resize', reposition);
    window.addEventListener('scroll', follow, true);
    return () => {
      window.removeEventListener('resize', reposition);
      window.removeEventListener('scroll', follow, true);
    };
  }, [expanded, items.length]);

  function close() {
    setOpen(false);
    setActive(-1);
    setEdited(false);
  }

  function choose(option: string) {
    if (onChoose === undefined) onChange(chosen(value, option, separator));
    else onChoose(option);
    close();
  }

  function track(event: SyntheticEvent<HTMLInputElement>) {
    setCaret(event.currentTarget.selectionStart);
  }

  function step(key: string, altKey: boolean) {
    if (!expanded) {
      setOpen(true);
      // the value of a whole list is the active one without a step
      setActive(altKey || whole ? -1 : key === 'ArrowDown' ? 0 : items.length - 1);
      return;
    }
    if (altKey) {
      if (key === 'ArrowUp') close();
      return;
    }
    const last = items.length - 1;
    if (key === 'ArrowDown') setActive(current >= last ? 0 : current + 1);
    else setActive(current <= 0 ? last : current - 1);
  }

  function keyDown(event: KeyboardEvent<HTMLInputElement>) {
    if (!readOnly && inLast) {
      if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
        event.preventDefault();
        step(event.key, event.altKey);
        return;
      }
      const option = current >= 0 ? items[current] : undefined;
      if (event.key === 'Enter' && option !== undefined) {
        event.preventDefault();
        choose(option);
        return;
      }
      if (event.key === 'Escape' && (expanded || noticed)) {
        // the dialog around the field closes only on the next Escape
        event.preventDefault();
        event.stopPropagation();
        close();
        return;
      }
    }
    onKeyDown?.(event);
  }

  function row(item: string) {
    const at = items.indexOf(item);
    return (
      <li
        key={item}
        id={optionId(at)}
        role="option"
        aria-selected={at === current}
        className="combobox-option"
        onClick={(event) => {
          // a label around the field would pass the click on and open the list again
          event.preventDefault();
          choose(item);
        }}
      >
        {item}
        {hints?.has(item) === true && (
          <>
            {' '}
            <span className="combobox-hint">{hints.get(item)}</span>
          </>
        )}
      </li>
    );
  }

  return (
    <div className={readOnly ? 'combobox read-only' : 'combobox'}>
      <div ref={fieldRef} className="combobox-field">
        <input
          {...aria}
          aria-describedby={described.length === 0 ? undefined : described.join(' ')}
          id={inputId}
          role="combobox"
          aria-autocomplete="list"
          aria-expanded={expanded}
          aria-controls={listId}
          aria-activedescendant={current >= 0 ? optionId(current) : undefined}
          className={className}
          value={value}
          placeholder={placeholder}
          maxLength={maxLength}
          readOnly={readOnly}
          title={title}
          autoComplete="off"
          spellCheck={false}
          onChange={(event) => {
            onChange(event.target.value);
            track(event);
            setOpen(true);
            setActive(-1);
            setEdited(true);
          }}
          onSelect={track}
          onClick={() => {
            setOpen(true);
          }}
          onFocus={() => {
            setFocused(true);
          }}
          onBlur={() => {
            close();
            setFocused(false);
            onBlur?.();
          }}
          onKeyDown={keyDown}
        />
        <ul
          ref={listRef}
          id={listId}
          role="listbox"
          className="combobox-list"
          aria-label={expanded ? aria['aria-label'] : undefined}
          aria-labelledby={expanded ? aria['aria-labelledby'] : undefined}
          hidden={!expanded}
          style={place}
          onMouseDown={(event) => {
            // keeps the focus in the field; a blur would save half a choice
            event.preventDefault();
          }}
        >
          {shown.map((section, group) => {
            if (section.label === null) return section.items.map(row);
            const labelId = `${listId}-group-${String(group)}`;
            return (
              <li key={`group-${section.label}`} role="group" aria-labelledby={labelId}>
                <div id={labelId} className="combobox-group-label">
                  {section.label}
                </div>
                <ul role="presentation">{section.items.map(row)}</ul>
              </li>
            );
          })}
        </ul>
      </div>
      {marked && (
        <p id={newId} className="combobox-new">
          {`New: ${fresh.join(', ')}`}
        </p>
      )}
      {focused && !readOnly && (
        // present from the focus on; a reader announces the text once it appears
        <p className="combobox-problem" role="status">
          {noticed ? problem : ''}
        </p>
      )}
    </div>
  );
}
