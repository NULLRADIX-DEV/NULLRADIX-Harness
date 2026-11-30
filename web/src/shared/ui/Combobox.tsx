import { useId, useLayoutEffect, useRef, useState, type KeyboardEvent } from 'react';
import './combobox.css';

export interface ComboboxProps {
  value: string;
  onChange: (text: string) => void;
  // Known values, none while loading; anything else can still be typed and gets a new badge.
  options: readonly string[] | undefined;
  // Set for a field holding a list; a suggestion then completes its last entry.
  separator?: string;
  // Shown while the list is open, such as when the known values could not be loaded.
  problem?: string | undefined;
  id?: string;
  className?: string;
  placeholder?: string;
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
  // The typed entry when no known value is exactly it.
  fresh: string | null;
}

// Known values holding the typed entry, those starting with it first; entries taken are left out.
export function suggest(
  options: readonly string[],
  value: string,
  separator?: string,
): Suggestions {
  const { done, term } = parts(value, separator);
  const needle = term.toLowerCase();
  const known = [...new Set(options)];
  const open = known.filter((option) => !done.includes(option));
  const holding = open.filter((option) => option.toLowerCase().includes(needle));
  const starting = holding.filter((option) => option.toLowerCase().startsWith(needle));
  const matches = [...starting, ...holding.filter((option) => !starting.includes(option))];
  const fresh = term !== '' && !known.includes(term) && !done.includes(term) ? term : null;
  return { matches, fresh };
}

function chosen(value: string, option: string, separator: string | undefined): string {
  if (separator === undefined) return option;
  const { done } = parts(value, separator);
  return [...done, option].map((entry) => `${entry}${separator} `).join('');
}

// Text field with a list of known values to pick from, after the ARIA combobox pattern.
export function Combobox({
  value,
  onChange,
  options,
  separator,
  problem,
  id,
  className,
  placeholder,
  readOnly = false,
  title,
  onBlur,
  onKeyDown,
  ...aria
}: ComboboxProps) {
  const own = useId();
  const inputId = id ?? own;
  const listId = `${inputId}-list`;
  const listRef = useRef<HTMLUListElement>(null);
  const [open, setOpen] = useState(false);
  const [active, setActive] = useState(-1);
  const newId = `${inputId}-new`;
  const { matches: items, fresh } = suggest(options ?? [], value, separator);
  const marked = fresh !== null && options !== undefined && problem === undefined && !readOnly;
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

  function keyDown(event: KeyboardEvent<HTMLInputElement>) {
    if (!readOnly) {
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
      if (event.key === 'Tab') close();
    }
    onKeyDown?.(event);
  }

  return (
    <div className={readOnly ? 'combobox read-only' : 'combobox'}>
      <div className="combobox-field">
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
          readOnly={readOnly}
          title={title}
          autoComplete="off"
          spellCheck={false}
          onChange={(event) => {
            onChange(event.target.value);
            setOpen(true);
            setActive(-1);
          }}
          onClick={() => {
            setOpen(true);
          }}
          onBlur={() => {
            close();
            onBlur?.();
          }}
          onKeyDown={keyDown}
        />
        {marked && (
          <span id={newId} className="combobox-new" title={`${fresh} is not in use yet`}>
            new
          </span>
        )}
        <ul
          ref={listRef}
          id={listId}
          role="listbox"
          className="combobox-list"
          aria-label={aria['aria-label']}
          aria-labelledby={aria['aria-labelledby']}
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
            </li>
          ))}
        </ul>
      </div>
      {noticed && (
        <p className="combobox-problem" role="status">
          {problem}
        </p>
      )}
    </div>
  );
}
