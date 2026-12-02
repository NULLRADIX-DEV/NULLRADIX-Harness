import { useEffect, useLayoutEffect, useRef, useState, type KeyboardEvent } from 'react';
import { createPortal } from 'react-dom';
import type { BadgeTone } from '../../shared/ui/Badge';
import { PRIORITIES, PRIORITY_LABELS } from '../tickets/labels';
import type { Priority } from '../tickets/queries';

const GAP = 4;

// The priority badge as a button opening the four priorities; arrows move, Escape closes.
export function PriorityMenu({
  priority,
  tone,
  cardKey,
  onPick,
}: {
  priority: Priority;
  tone: BadgeTone;
  cardKey: string;
  onPick: (priority: Priority) => void;
}) {
  const [open, setOpen] = useState(false);
  const [place, setPlace] = useState<{ left: number; top: number } | null>(null);
  const trigger = useRef<HTMLButtonElement>(null);
  const popup = useRef<HTMLDivElement>(null);
  const placed = place !== null;

  function close(refocus: boolean) {
    setOpen(false);
    setPlace(null);
    if (refocus) trigger.current?.focus();
  }
  useLayoutEffect(() => {
    if (!open) return;
    const rect = trigger.current?.getBoundingClientRect();
    if (rect) setPlace({ left: rect.left, top: rect.bottom + GAP });
  }, [open]);
  useEffect(() => {
    if (!placed) return undefined;
    popup.current?.querySelector<HTMLElement>('[aria-checked="true"]')?.focus();
    function outside(event: PointerEvent) {
      const target = event.target;
      if (!(target instanceof Node)) return;
      if (popup.current?.contains(target) || trigger.current?.contains(target)) return;
      close(false);
    }
    function away(event: Event) {
      if (!popup.current?.contains(event.target as Node | null)) close(false);
    }
    document.addEventListener('pointerdown', outside);
    window.addEventListener('scroll', away, true);
    window.addEventListener('resize', away);
    return () => {
      document.removeEventListener('pointerdown', outside);
      window.removeEventListener('scroll', away, true);
      window.removeEventListener('resize', away);
    };
  }, [placed]);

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
    const items = Array.from(
      event.currentTarget.querySelectorAll<HTMLElement>('[role="menuitemradio"]'),
    );
    const at = items.findIndex((item) => item === document.activeElement);
    const last = items.length - 1;
    const target = {
      ArrowDown: items[at < last ? at + 1 : 0],
      ArrowUp: items[at > 0 ? at - 1 : last],
      Home: items[0],
      End: items[last],
    }[event.key];
    if (target === undefined) return;
    event.preventDefault();
    target.focus();
  }

  return (
    <>
      <button
        ref={trigger}
        type="button"
        className={`badge ${tone === 'neutral' ? '' : tone} prio-${priority} card-prio`}
        aria-haspopup="menu"
        aria-expanded={open}
        aria-label={`Priority ${PRIORITY_LABELS[priority]}, change`}
        onClick={(event) => {
          event.stopPropagation();
          if (open) close(false);
          else setOpen(true);
        }}
      >
        {PRIORITY_LABELS[priority]}
      </button>
      {open &&
        createPortal(
          <div
            ref={popup}
            className="menu db-prio-menu"
            role="menu"
            aria-label={`Priority of ${cardKey}`}
            style={place ?? { visibility: 'hidden' }}
            onKeyDown={onKeyDown}
            onClick={(event) => {
              event.stopPropagation();
            }}
          >
            {PRIORITIES.map((each) => (
              <button
                key={each}
                type="button"
                role="menuitemradio"
                aria-checked={each === priority}
                className="btn"
                onClick={() => {
                  close(true);
                  if (each !== priority) onPick(each);
                }}
              >
                {PRIORITY_LABELS[each]}
              </button>
            ))}
          </div>,
          document.body,
        )}
    </>
  );
}
