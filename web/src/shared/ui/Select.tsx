import {
  useEffect,
  useId,
  useLayoutEffect,
  useRef,
  useState,
  type CSSProperties,
  type KeyboardEvent,
} from 'react';
import { createPortal } from 'react-dom';
import './select.css';

export interface SelectOption {
  value: string;
  label: string;
  disabled?: boolean;
}

export interface SelectGroup {
  label: string;
  options: readonly SelectOption[];
}

export type SelectItem = SelectOption | SelectGroup;

export interface SelectProps {
  value: string;
  onChange: (value: string) => void;
  options: readonly SelectItem[];
  // Sent with a form as a hidden field.
  name?: string;
  id?: string;
  // Lands on the outer box, which sizes the control.
  className?: string;
  // Shown while no option matches the value.
  placeholder?: string;
  disabled?: boolean;
  // Stays focusable but neither opens nor changes, such as while a save runs.
  locked?: boolean;
  title?: string | undefined;
  'aria-label'?: string;
  'aria-labelledby'?: string;
  'aria-describedby'?: string | undefined;
  'aria-invalid'?: true | undefined;
}

// Gap to the control and to the window edge, and the tallest list.
const GAP = 4;
const EDGE = 8;
const MAX_HEIGHT = 280;
const PAGE = 10;
// Letters typed less than this many ms apart search for the word they spell.
const TYPING_MS = 500;

const LIST_CLASS = 'select-list';

// Whether an event came from inside an open list, which sits outside the panel its select is in.
export function inSelectList(event: Event): boolean {
  return event
    .composedPath()
    .some((node) => node instanceof Element && node.classList.contains(LIST_CLASS));
}

function isGroup(item: SelectItem): item is SelectGroup {
  return 'options' in item;
}

function flatten(items: readonly SelectItem[]): SelectOption[] {
  return items.flatMap((item) => (isGroup(item) ? item.options : [item]));
}

// Choice list after the ARIA select-only combobox pattern; the list opens over the page.
export function Select({
  value,
  onChange,
  options,
  name,
  id,
  className,
  placeholder = '',
  disabled = false,
  locked = false,
  title,
  ...aria
}: SelectProps) {
  const own = useId();
  const triggerId = id ?? own;
  const listId = `${triggerId}-list`;
  const triggerRef = useRef<HTMLButtonElement>(null);
  const listRef = useRef<HTMLDivElement>(null);
  const typed = useRef({ text: '', timer: 0 });
  const [open, setOpen] = useState(false);
  const [active, setActive] = useState(-1);
  const [place, setPlace] = useState<CSSProperties>({});
  const flat = flatten(options);
  const selected = flat.findIndex((option) => option.value === value);
  const inert = disabled || locked;
  const showing = open && !inert;
  const optionId = (at: number) => `${listId}-${String(at)}`;

  useEffect(() => {
    const entry = typed.current;
    return () => {
      window.clearTimeout(entry.timer);
    };
  }, []);

  useLayoutEffect(() => {
    if (!showing) return;
    function reposition() {
      const trigger = triggerRef.current;
      const list = listRef.current;
      if (!trigger || !list) return;
      const rect = trigger.getBoundingClientRect();
      const below = window.innerHeight - rect.bottom - GAP - EDGE;
      const above = rect.top - GAP - EDGE;
      const upward = list.scrollHeight + 2 > below && above > below;
      setPlace({
        left: rect.left,
        minWidth: rect.width,
        maxWidth: Math.max(rect.width, window.innerWidth - rect.left - EDGE),
        maxHeight: Math.min(MAX_HEIGHT, upward ? above : below),
        ...(upward ? { bottom: window.innerHeight - rect.top + GAP } : { top: rect.bottom + GAP }),
      });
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
  }, [showing, flat.length]);

  useLayoutEffect(() => {
    const list = listRef.current;
    const option =
      showing && active >= 0 ? document.getElementById(`${listId}-${String(active)}`) : null;
    if (!list || !option) return;
    const box = list.getBoundingClientRect();
    const item = option.getBoundingClientRect();
    if (item.top < box.top) list.scrollTop -= box.top - item.top;
    else if (item.bottom > box.bottom) list.scrollTop += item.bottom - box.bottom;
  }, [showing, active, place, listId]);

  useEffect(() => {
    if (!showing) return;
    function outside(event: Event) {
      const target = event.target;
      if (!(target instanceof Node)) return;
      if (triggerRef.current?.contains(target) || listRef.current?.contains(target)) return;
      setOpen(false);
    }
    document.addEventListener('pointerdown', outside, true);
    return () => {
      document.removeEventListener('pointerdown', outside, true);
    };
  }, [showing]);

  function enabled(at: number): boolean {
    return flat[at]?.disabled !== true;
  }

  // The enabled option `steps` away from `from`, stopping at the ends.
  function stepFrom(from: number, steps: number): number {
    const way = steps < 0 ? -1 : 1;
    let found = from;
    let left = Math.abs(steps);
    for (let at = from + way; at >= 0 && at < flat.length && left > 0; at += way) {
      if (!enabled(at)) continue;
      found = at;
      left -= 1;
    }
    if (found >= 0) return found;
    return way > 0
      ? flat.findIndex((_, at) => enabled(at))
      : flat.findLastIndex((_, at) => enabled(at));
  }

  function first(): number {
    return flat.findIndex((_, at) => enabled(at));
  }

  function last(): number {
    return flat.findLastIndex((_, at) => enabled(at));
  }

  function start(): number {
    return selected >= 0 && enabled(selected) ? selected : first();
  }

  function openAt(at: number) {
    setActive(at);
    setOpen(true);
  }

  function close() {
    window.clearTimeout(typed.current.timer);
    typed.current.text = '';
    setOpen(false);
    setActive(-1);
  }

  function choose(at: number) {
    const option = flat[at];
    if (option === undefined || option.disabled === true) return;
    if (option.value !== value) onChange(option.value);
    close();
    triggerRef.current?.focus();
  }

  // The enabled option whose label begins with what was typed, after the current one when cycling.
  function match(text: string, from: number): number {
    const same = text.split('').every((letter) => letter === text.charAt(0));
    const needle = same ? text.charAt(0) : text;
    const begin = same ? from + 1 : Math.max(from, 0);
    for (let step = 0; step < flat.length; step += 1) {
      const at = (begin + step) % flat.length;
      if (enabled(at) && flat[at]?.label.toLowerCase().startsWith(needle)) return at;
    }
    return -1;
  }

  function typeAhead(letter: string, from: number): number {
    const entry = typed.current;
    window.clearTimeout(entry.timer);
    entry.text += letter.toLowerCase();
    entry.timer = window.setTimeout(() => {
      entry.text = '';
    }, TYPING_MS);
    return match(entry.text, from);
  }

  function keyDown(event: KeyboardEvent<HTMLButtonElement>) {
    if (inert) return;
    const { key } = event;
    if (key === 'Tab') {
      close();
      return;
    }
    if (key === 'Escape') {
      if (!open) return;
      // the dialog around the control closes only on the next Escape
      event.preventDefault();
      event.stopPropagation();
      close();
      return;
    }
    if (event.ctrlKey || event.metaKey) return;
    const from = open ? active : start();
    const typing = key.length === 1 && !event.altKey;
    let to: number | null = null;
    if (key === 'ArrowDown' || key === 'ArrowUp') {
      if (event.altKey && key === 'ArrowUp') {
        event.preventDefault();
        if (open && active >= 0) choose(active);
        else close();
        return;
      }
      to = event.altKey ? start() : open ? stepFrom(from, key === 'ArrowDown' ? 1 : -1) : start();
    } else if (key === 'Home') to = first();
    else if (key === 'End') to = last();
    else if (key === 'PageDown') to = open ? stepFrom(from, PAGE) : start();
    else if (key === 'PageUp') to = open ? stepFrom(from, -PAGE) : start();
    else if (key === 'Enter' || (key === ' ' && typed.current.text === '')) {
      event.preventDefault();
      if (open && active >= 0) choose(active);
      else if (open) close();
      else openAt(start());
      return;
    } else if (typing) {
      event.preventDefault();
      const at = typeAhead(key, from);
      if (at >= 0) openAt(at);
      return;
    }
    if (to === null) return;
    event.preventDefault();
    if (to >= 0) openAt(to);
  }

  return (
    <div className={className === undefined ? 'select' : `select ${className}`}>
      <button
        {...aria}
        ref={triggerRef}
        id={triggerId}
        type="button"
        role="combobox"
        className="select-trigger"
        title={title}
        disabled={disabled}
        aria-disabled={locked || undefined}
        aria-haspopup="listbox"
        aria-expanded={showing}
        aria-controls={listId}
        aria-activedescendant={showing && active >= 0 ? optionId(active) : undefined}
        onClick={() => {
          if (inert) return;
          if (showing) close();
          else openAt(start());
          triggerRef.current?.focus();
        }}
        onKeyDown={keyDown}
        onKeyUp={(event) => {
          // a button would click on the release of the space key
          if (event.key === ' ') event.preventDefault();
        }}
        onBlur={close}
      >
        <span className="select-value">{flat[selected]?.label ?? placeholder}</span>
        <svg
          className="select-chevron"
          width="12"
          height="12"
          viewBox="0 0 12 12"
          fill="none"
          stroke="currentColor"
          strokeWidth="1.5"
          strokeLinecap="round"
          strokeLinejoin="round"
          aria-hidden="true"
        >
          <path d="M3 4.5 6 7.5 9 4.5" />
        </svg>
      </button>
      {name !== undefined && <input type="hidden" name={name} value={value} disabled={disabled} />}
      {showing &&
        createPortal(
          <div
            ref={listRef}
            id={listId}
            role="listbox"
            className={LIST_CLASS}
            style={place}
            aria-label={aria['aria-label']}
            aria-labelledby={aria['aria-labelledby']}
            onMouseDown={(event) => {
              // keeps the focus on the control; a blur would close the list first
              event.preventDefault();
            }}
          >
            {renderItems()}
          </div>,
          document.body,
        )}
    </div>
  );

  function renderItems() {
    let at = 0;
    function row(option: SelectOption) {
      const index = at;
      at += 1;
      const on = option.value === value;
      const classes = ['select-option'];
      if (on) classes.push('is-selected');
      if (index === active) classes.push('is-active');
      if (option.disabled === true) classes.push('is-disabled');
      return (
        <div
          key={option.value}
          id={optionId(index)}
          role="option"
          className={classes.join(' ')}
          aria-selected={on}
          aria-disabled={option.disabled === true ? true : undefined}
          onMouseMove={() => {
            if (option.disabled !== true && index !== active) setActive(index);
          }}
          onClick={() => {
            choose(index);
          }}
        >
          <span className="select-option-label">{option.label}</span>
          {on && (
            <svg
              className="select-check"
              width="14"
              height="14"
              viewBox="0 0 14 14"
              fill="none"
              stroke="currentColor"
              strokeWidth="1.75"
              strokeLinecap="round"
              strokeLinejoin="round"
              aria-hidden="true"
            >
              <path d="M3 7.5 5.8 10 11 4" />
            </svg>
          )}
        </div>
      );
    }
    return options.map((item, group) => {
      if (!isGroup(item)) return row(item);
      const labelId = `${listId}-group-${String(group)}`;
      return (
        <div key={`group-${item.label}`} role="group" aria-labelledby={labelId}>
          <div id={labelId} className="select-group-label">
            {item.label}
          </div>
          {item.options.map(row)}
        </div>
      );
    });
  }
}
