import {
  useId,
  useLayoutEffect,
  useRef,
  useState,
  type ChangeEvent,
  type KeyboardEvent,
} from 'react';
import './combobox.css';

type FieldElement = HTMLInputElement | HTMLTextAreaElement;

export interface ComboboxProps {
  value: string;
  onChange: (text: string) => void;
  // Known values, none while loading; anything else can still be typed and is listed as new.
  options: readonly string[] | undefined;
  // Shown after an option and searched as well, such as the title of a ticket key.
  hints?: ReadonlyMap<string, string> | undefined;
  // Set for a field holding a list; a suggestion then completes its last entry.
  separator?: string;
  // A text area with this many rows, one entry per line; arrow keys move the caret while closed.
  rows?: number;
  // Shown while the list is open, such as when the known values could not be loaded.
  problem?: string | undefined;
  // Off for keys of tickets and questions, where an unknown entry names nothing new.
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
  onKeyDown?: (event: KeyboardEvent<FieldElement>) => void;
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
  // Entries of the field no known value is exactly, each once, in the order typed.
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
  const known = [...new Set(options)];
  const open = known.filter((option) => !done.includes(option));
  const found = (text: string) => text.toLowerCase().includes(needle);
  const holding = open.filter((option) => found(option) || found(hints?.get(option) ?? ''));
  const starting = holding.filter((option) => option.toLowerCase().startsWith(needle));
  const matches = [...starting, ...holding.filter((option) => !starting.includes(option))];
  const entries = [...done, term].filter((entry) => entry !== '');
  const fresh = [...new Set(entries)].filter((entry) => !known.includes(entry));
  return { matches, fresh };
}

function chosen(value: string, option: string, separator: string | undefined): string {
  if (separator === undefined) return option;
  const { done } = parts(value, separator);
  const joint = separator.trim() === '' ? separator : `${separator} `;
  return [...done, option].map((entry) => `${entry}${joint}`).join('');
}

// Text field with a list of known values to pick from, after the ARIA combobox pattern.
export function Combobox({
  value,
  onChange,
  options,
  hints,
  separator,
  rows,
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
  const [open, setOpen] = useState(false);
  const [focused, setFocused] = useState(false);
  const [active, setActive] = useState(-1);
  const { matches: items, fresh } = suggest(options ?? [], value, separator, hints);
  const marked =
    marksNew && fresh.length > 0 && options !== undefined && problem === undefined && !readOnly;
  const described = [aria['aria-describedby'], marked ? newId : undefined].filter(Boolean);
  const showing = open && !readOnly;
  const expanded = showing && items.length > 0;
  const noticed = showing && problem !== undefined;
  const current = expanded && active >= 0 && active < items.length ? active : -1;
  const optionId = (at: number) => `${listId}-${String(at)}`;

  useLayoutEffect(() => {
    const list = listRef.current;
    const option = current >= 0 ? list?.children.item(current) : null;
    if (!list || !(option instanceof HTMLElement)) return;
    if (option.offsetTop < list.scrollTop) list.scrollTop = option.offsetTop;
    const bottom = option.offsetTop + option.offsetHeight;
    if (bottom > list.scrollTop + list.clientHeight) list.scrollTop = bottom - list.clientHeight;
  }, [current]);

  function close() {
    setOpen(false);
    setActive(-1);
  }

  function choose(option: string) {
    onChange(chosen(value, option, separator));
    close();
  }

  function step(key: string, altKey: boolean) {
    if (!expanded) {
      setOpen(true);
      setActive(altKey ? -1 : key === 'ArrowDown' ? 0 : items.length - 1);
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

  function keyDown(event: KeyboardEvent<FieldElement>) {
    if (!readOnly) {
      const arrow = event.key === 'ArrowDown' || event.key === 'ArrowUp';
      // a closed text area keeps its arrows for the caret; Alt+Down still opens it
      if (arrow && (rows === undefined || expanded || event.altKey)) {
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

  const field = {
    ...aria,
    'aria-describedby': described.length === 0 ? undefined : described.join(' '),
    id: inputId,
    role: 'combobox',
    'aria-autocomplete': 'list' as const,
    'aria-expanded': expanded,
    'aria-controls': listId,
    'aria-activedescendant': current >= 0 ? optionId(current) : undefined,
    className,
    value,
    placeholder,
    maxLength,
    readOnly,
    title,
    autoComplete: 'off',
    spellCheck: false,
    onChange: (event: ChangeEvent<FieldElement>) => {
      onChange(event.target.value);
      setOpen(true);
      setActive(-1);
    },
    onClick: () => {
      setOpen(true);
    },
    onFocus: () => {
      setFocused(true);
    },
    onBlur: () => {
      close();
      setFocused(false);
      onBlur?.();
    },
    onKeyDown: keyDown,
  };

  return (
    <div className={readOnly ? 'combobox read-only' : 'combobox'}>
      <div className="combobox-field">
        {rows === undefined ? <input {...field} /> : <textarea {...field} rows={rows} />}
        <ul
          ref={listRef}
          id={listId}
          role="listbox"
          className="combobox-list"
          aria-label={expanded ? aria['aria-label'] : undefined}
          aria-labelledby={expanded ? aria['aria-labelledby'] : undefined}
          hidden={!expanded}
          onMouseDown={(event) => {
            // keeps the focus in the field; a blur would save half a choice
            event.preventDefault();
          }}
        >
          {items.map((item, at) => (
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
          ))}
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
