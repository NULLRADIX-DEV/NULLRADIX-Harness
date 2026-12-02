import {
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
  type KeyboardEvent,
  type MouseEvent,
} from 'react';
import { createPortal } from 'react-dom';
import { CheckIcon } from '../../shared/ui/icons';
import type { TicketCard } from '../tickets/queries';
import { labelEdit, useIsEditingLabels } from './editStore';
import type { CardEdit } from './useCardEdit';

const GAP = 4;
const IDLE_MS = 600;
const MAX_LABEL = 40;

function sameList(a: readonly string[], b: readonly string[]): boolean {
  return a.length === b.length && a.every((label, at) => label === b[at]);
}

function LabelPopover({
  anchor,
  ticket,
  edit,
}: {
  anchor: HTMLElement;
  ticket: TicketCard;
  edit: CardEdit;
}) {
  const [draft, setDraft] = useState<string[]>(() => [...ticket.labels]);
  const [known] = useState(() => edit.knownLabels());
  const [text, setText] = useState('');
  const [place, setPlace] = useState<{ left: number; top: number } | null>(null);
  const popup = useRef<HTMLDivElement>(null);
  const input = useRef<HTMLInputElement>(null);
  const latest = useRef(draft);
  const sent = useRef<readonly string[]>(ticket.labels);
  const timer = useRef<number | undefined>(undefined);
  const alive = useRef(true);
  const card = useRef(ticket);

  function flush() {
    window.clearTimeout(timer.current);
    const next = latest.current;
    const before = sent.current;
    if (sameList(next, before)) return;
    sent.current = next;
    void edit.setLabels(card.current, next).then((saved) => {
      if (saved) return;
      sent.current = before;
      if (!alive.current) return;
      latest.current = [...before];
      setDraft(latest.current);
    });
  }
  const flushRef = useRef(flush);
  useEffect(() => {
    card.current = ticket;
    flushRef.current = flush;
  });

  function change(next: string[]) {
    latest.current = next;
    setDraft(next);
    window.clearTimeout(timer.current);
    timer.current = window.setTimeout(() => {
      flushRef.current();
    }, IDLE_MS);
  }
  function toggle(label: string) {
    change(
      latest.current.includes(label)
        ? latest.current.filter((each) => each !== label)
        : [...latest.current, label],
    );
  }
  function close(refocus: boolean) {
    labelEdit.stop(ticket.key);
    if (refocus) anchor.focus();
  }

  useEffect(() => {
    alive.current = true;
    return () => {
      alive.current = false;
      flushRef.current();
    };
  }, []);
  useLayoutEffect(() => {
    const pop = popup.current;
    if (!pop) return;
    const rect = anchor.getBoundingClientRect();
    const below = rect.bottom + GAP;
    const above = rect.top - GAP - pop.offsetHeight;
    const fitsBelow = below + pop.offsetHeight <= window.innerHeight - GAP;
    const left = Math.max(GAP, Math.min(rect.left, window.innerWidth - pop.offsetWidth - GAP));
    setPlace({ left, top: fitsBelow || above < GAP ? below : above });
  }, [anchor]);
  const placed = place !== null;
  // The unplaced popup is only transparent, so it can take focus at once
  useEffect(() => {
    if (placed) input.current?.focus();
  }, [placed]);
  useEffect(() => {
    function outside(event: PointerEvent) {
      const target = event.target;
      if (!(target instanceof Node)) return;
      if (popup.current?.contains(target) || anchor.contains(target)) return;
      labelEdit.stop(ticket.key);
    }
    function away(event: Event) {
      if (!popup.current?.contains(event.target as Node | null)) labelEdit.stop(ticket.key);
    }
    document.addEventListener('pointerdown', outside);
    window.addEventListener('scroll', away, true);
    window.addEventListener('resize', away);
    return () => {
      document.removeEventListener('pointerdown', outside);
      window.removeEventListener('scroll', away, true);
      window.removeEventListener('resize', away);
    };
  }, [anchor, ticket.key]);

  const options = [...new Set([...known, ...draft])].sort((a, b) => a.localeCompare(b));
  const needle = text.trim().toLowerCase();
  const shown = options.filter((label) => label.toLowerCase().includes(needle));
  const exact = options.find((label) => label.toLowerCase() === needle);

  function onInputKey(event: KeyboardEvent<HTMLInputElement>) {
    if (event.key === 'Enter') {
      event.preventDefault();
      const name = text.replaceAll(',', ' ').trim();
      if (name === '') return;
      const label = exact ?? name;
      if (!latest.current.includes(label)) change([...latest.current, label]);
      setText('');
    } else if (event.key === 'Backspace' && text === '' && latest.current.length > 0) {
      event.preventDefault();
      change(latest.current.slice(0, -1));
    }
  }
  function onKeyDown(event: KeyboardEvent<HTMLDivElement>) {
    event.stopPropagation();
    if (event.key === 'Escape') {
      event.preventDefault();
      close(true);
      return;
    }
    if (event.key === 'Tab') {
      close(false);
      return;
    }
    const items = Array.from(event.currentTarget.querySelectorAll<HTMLElement>('[role="option"]'));
    const at = items.findIndex((item) => item === document.activeElement);
    const last = items.length - 1;
    const inField = document.activeElement === input.current;
    const target = {
      ArrowDown: items[inField ? 0 : Math.min(at + 1, last)],
      ArrowUp: at <= 0 ? input.current : items[at - 1],
      Home: inField ? undefined : items[0],
      End: inField ? undefined : items[last],
    }[event.key];
    if (target === undefined || target === null) return;
    event.preventDefault();
    target.focus();
  }

  return createPortal(
    <div
      ref={popup}
      className="db-label-pop"
      role="group"
      aria-label={`Labels of ${ticket.key}`}
      style={place ?? { opacity: 0 }}
      onKeyDown={onKeyDown}
      onClick={(event) => {
        event.stopPropagation();
      }}
    >
      <input
        ref={input}
        type="text"
        className="db-label-filter"
        aria-label="Filter or add a label"
        placeholder="Filter or add a label"
        maxLength={MAX_LABEL}
        value={text}
        onChange={(event) => {
          setText(event.target.value);
        }}
        onKeyDown={onInputKey}
      />
      <div className="db-label-list" role="listbox" aria-multiselectable="true" aria-label="Labels">
        {shown.map((label) => {
          const on = draft.includes(label);
          return (
            <button
              key={label}
              type="button"
              role="option"
              aria-selected={on}
              className="db-label-option"
              onClick={() => {
                toggle(label);
              }}
            >
              <span className="db-label-check" aria-hidden="true">
                {on && <CheckIcon />}
              </span>
              <span className="db-label-name">{label}</span>
            </button>
          );
        })}
      </div>
      {needle !== '' && exact === undefined && (
        <p className="db-label-hint">Press Enter to add {text.trim()}</p>
      )}
      {options.length === 0 && needle === '' && <p className="db-label-hint">No labels yet</p>}
    </div>,
    document.body,
  );
}

// The labels of a card as one button opening a popover to change them.
export function LabelEdit({
  ticket,
  edit,
  floating,
}: {
  ticket: TicketCard;
  edit: CardEdit;
  floating: boolean;
}) {
  const open = useIsEditingLabels(ticket.key);
  const [anchor, setAnchor] = useState<HTMLButtonElement | null>(null);
  const { labels } = ticket;
  const name = labels.length > 0 ? `Labels ${labels.join(', ')}, change` : 'Add a label';
  function toggle(event: MouseEvent<HTMLButtonElement>) {
    event.stopPropagation();
    if (open) labelEdit.stop(ticket.key);
    else labelEdit.start(ticket.key);
  }
  return (
    <>
      <button
        ref={setAnchor}
        type="button"
        className={floating ? 'card-label-edit is-floating' : 'card-label-edit'}
        aria-haspopup="listbox"
        aria-expanded={open}
        aria-label={name}
        onClick={toggle}
      >
        {labels.map((label) => (
          <span key={label} className="tag">
            {label}
          </span>
        ))}
        <span className="card-label-add" aria-hidden="true">
          +
        </span>
      </button>
      {open && anchor && <LabelPopover anchor={anchor} ticket={ticket} edit={edit} />}
    </>
  );
}
