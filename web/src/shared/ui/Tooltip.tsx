import { useEffect, useId, useLayoutEffect, useRef, useState, type ReactNode } from 'react';
import { createPortal } from 'react-dom';
import './tooltip.css';

const SHOW_DELAY = 400;
const GAP = 8;
const EDGE = 8;

interface Placed {
  left: number;
  top: number;
  below: boolean;
}

// A hint for one trigger: after a short hover, at once on keyboard focus.
export function Tooltip({
  label,
  shortcut,
  children,
}: {
  label: string;
  shortcut?: string | undefined;
  children: ReactNode;
}) {
  const id = useId();
  const wrap = useRef<HTMLSpanElement>(null);
  const tip = useRef<HTMLSpanElement>(null);
  const timer = useRef<number | undefined>(undefined);
  const pointer = useRef(false);
  const [open, setOpen] = useState(false);
  const [placed, setPlaced] = useState<Placed | null>(null);

  function hide() {
    window.clearTimeout(timer.current);
    setOpen(false);
    setPlaced(null);
  }

  useEffect(
    () => () => {
      window.clearTimeout(timer.current);
    },
    [],
  );

  useEffect(() => {
    const trigger = wrap.current?.firstElementChild;
    if (!trigger || !open) return;
    trigger.setAttribute('aria-describedby', id);
    return () => {
      trigger.removeAttribute('aria-describedby');
    };
  }, [open, id]);

  useLayoutEffect(() => {
    const anchor = wrap.current?.getBoundingClientRect();
    const box = tip.current?.getBoundingClientRect();
    if (!open || !anchor || !box) return;
    const below = anchor.top - box.height - GAP < EDGE;
    const centered = anchor.left + anchor.width / 2 - box.width / 2;
    const left = Math.max(EDGE, Math.min(centered, window.innerWidth - box.width - EDGE));
    const top = below ? anchor.bottom + GAP : anchor.top - box.height - GAP;
    setPlaced({ left, top, below });
  }, [open, label, shortcut]);

  return (
    <span
      ref={wrap}
      className="tooltip-anchor"
      onPointerEnter={(event) => {
        if (event.pointerType === 'touch') return;
        window.clearTimeout(timer.current);
        timer.current = window.setTimeout(() => {
          setOpen(true);
        }, SHOW_DELAY);
      }}
      onPointerLeave={hide}
      onPointerDown={() => {
        pointer.current = true;
        hide();
      }}
      onFocus={() => {
        // a click focuses too; only keyboard focus shows the hint
        if (pointer.current) pointer.current = false;
        else setOpen(true);
      }}
      onBlur={hide}
      onKeyDown={(event) => {
        if (event.key === 'Escape') hide();
      }}
    >
      {children}
      {open &&
        createPortal(
          <span
            ref={tip}
            id={id}
            role="tooltip"
            className="tooltip"
            data-below={placed?.below ? '' : undefined}
            style={placed ? { left: placed.left, top: placed.top } : { visibility: 'hidden' }}
          >
            {label}
            {shortcut && <kbd>{shortcut}</kbd>}
          </span>,
          document.body,
        )}
    </span>
  );
}
