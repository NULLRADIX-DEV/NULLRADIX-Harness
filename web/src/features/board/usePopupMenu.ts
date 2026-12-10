import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
  type KeyboardEvent,
  type RefObject,
} from 'react';

const GAP = 4;
// the room a menu keeps to the edge of the window
const MARGIN = 8;

export interface PopupMenu {
  open: boolean;
  // null until the menu is measured; it stays hidden until then
  place: { left: number; top: number } | null;
  trigger: RefObject<HTMLButtonElement | null>;
  popup: RefObject<HTMLDivElement | null>;
  toggle: () => void;
  close: (refocus: boolean) => void;
  onKeyDown: (event: KeyboardEvent<HTMLDivElement>) => void;
}

// A menu opened from a button: below it, inside the window, closed by a click away or Escape.
export function usePopupMenu(): PopupMenu {
  const [open, setOpen] = useState(false);
  const [place, setPlace] = useState<{ left: number; top: number } | null>(null);
  const trigger = useRef<HTMLButtonElement>(null);
  const popup = useRef<HTMLDivElement>(null);
  const placed = place !== null;

  const close = useCallback((refocus: boolean) => {
    setOpen(false);
    setPlace(null);
    if (refocus) trigger.current?.focus();
  }, []);
  const toggle = useCallback(() => {
    if (open) close(false);
    else setOpen(true);
  }, [open, close]);

  // the menu is in the page, hidden, so its width is known before it shows
  useLayoutEffect(() => {
    if (!open) return;
    const rect = trigger.current?.getBoundingClientRect();
    if (!rect) return;
    const width = popup.current?.offsetWidth ?? 0;
    const left = Math.max(MARGIN, Math.min(rect.left, window.innerWidth - width - MARGIN));
    setPlace({ left, top: rect.bottom + GAP });
  }, [open]);
  useEffect(() => {
    if (!placed) return undefined;
    const menu = popup.current;
    // the chosen item, else the first
    const start =
      menu?.querySelector<HTMLElement>('[aria-checked="true"]') ??
      menu?.querySelector<HTMLElement>('[role^="menuitem"]');
    start?.focus();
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
  }, [placed, close]);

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

  return { open, place, trigger, popup, toggle, close, onKeyDown };
}
