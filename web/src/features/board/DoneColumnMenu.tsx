import { useEffect, useLayoutEffect, useRef, useState, type KeyboardEvent } from 'react';
import { createPortal } from 'react-dom';
import { StrokeIcon } from '../../shared/ui/icons';
import type { DoneGrouping } from './doneSections';

const GAP = 4;
const GROUPINGS: readonly { value: DoneGrouping; label: string }[] = [
  { value: 'time', label: 'Time' },
  { value: 'spec', label: 'Spec' },
];

// The options of the done column: how it groups, and whether archived cards show.
export function DoneColumnMenu({
  grouping,
  onGrouping,
  archivable,
  showArchived,
  onShowArchived,
}: {
  grouping: DoneGrouping;
  onGrouping: (grouping: DoneGrouping) => void;
  // how many done cards the archive rule applies to
  archivable: number;
  showArchived: boolean;
  onShowArchived: (show: boolean) => void;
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
      event.currentTarget.querySelectorAll<HTMLElement>('[role^="menuitem"]'),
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
        className="db-column-menu-button"
        aria-haspopup="menu"
        aria-expanded={open}
        aria-label="Done column options"
        onClick={() => {
          if (open) close(false);
          else setOpen(true);
        }}
      >
        <StrokeIcon>
          <circle cx="5" cy="12" r="1.2" />
          <circle cx="12" cy="12" r="1.2" />
          <circle cx="19" cy="12" r="1.2" />
        </StrokeIcon>
      </button>
      {open &&
        createPortal(
          <div
            ref={popup}
            className="menu db-column-menu"
            role="menu"
            aria-label="Done column options"
            style={place ?? { visibility: 'hidden' }}
            onKeyDown={onKeyDown}
          >
            <div role="group" aria-label="Group by">
              <div className="db-column-menu-heading" aria-hidden="true">
                Group by
              </div>
              {GROUPINGS.map(({ value, label }) => (
                <button
                  key={value}
                  type="button"
                  role="menuitemradio"
                  aria-checked={grouping === value}
                  className="btn"
                  onClick={() => {
                    close(true);
                    if (value !== grouping) onGrouping(value);
                  }}
                >
                  {label}
                </button>
              ))}
            </div>
            {archivable > 0 && (
              <button
                type="button"
                role="menuitemcheckbox"
                aria-checked={showArchived}
                className="btn"
                onClick={() => {
                  close(true);
                  onShowArchived(!showArchived);
                }}
              >
                {`Show archived (${String(archivable)})`}
              </button>
            )}
          </div>,
          document.body,
        )}
    </>
  );
}
