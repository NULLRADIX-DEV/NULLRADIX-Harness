import { useEffect, useEffectEvent } from 'react';
import { useToast } from '../../shared/ui/Toast';
import type { ActiveWork } from '../runs/activeWork';
import { COLUMNS } from '../tickets/labels';
import type { Column, TicketCard } from '../tickets/queries';
import { scrollAtEdge } from './edgeScroll';
import { hideGhost, placeGhost, showGhost } from './ghostPlace';
import { dragStore } from './dragStore';
import { holdingRun } from './hold';
import { TOUCH_HOLD_MS, TouchGesture } from './touchGesture';

interface TouchDragOptions {
  cardOf: (key: string) => TicketCard | undefined;
  groupOf: (card: TicketCard) => readonly TicketCard[];
  drop: (card: TicketCard, target: Column, group: readonly TicketCard[]) => void;
  heldBy: (key: string) => ActiveWork | undefined;
}

// Fields and open menus keep their own touches.
const OWN_TOUCH = 'input, textarea, select, [contenteditable], [role="menu"], [role="listbox"]';

function sectionAt(x: number, y: number): HTMLElement | null {
  return document.elementFromPoint(x, y)?.closest<HTMLElement>('section.db-column') ?? null;
}

function columnAt(x: number, y: number): Column | null {
  const status = sectionAt(x, y)?.dataset['status'];
  return COLUMNS.find((column) => column === status) ?? null;
}

// Moves a card between columns with a finger: a long press picks it up, lifting it drops it.
export function useTouchDrag(board: HTMLElement | null, options: TouchDragOptions) {
  const toast = useToast();
  // the listeners below outlive a render; this reads the options of the latest one
  const latest = useEffectEvent(() => options);
  const tellHeld = useEffectEvent((work: ActiveWork, key: string) => {
    toast({ message: holdingRun(work, key) });
  });

  useEffect(() => {
    if (board === null) return undefined;
    const root: HTMLElement = board;
    const gesture = new TouchGesture();
    let listening: AbortController | null = null;
    let timer: ReturnType<typeof setTimeout> | undefined;
    let source: HTMLElement | null = null;
    let carrying = false;
    let swallowClick = false;
    let frame: number | null = null;
    const finger = { x: 0, y: 0 };

    // Ends the gesture on the page and, when it carried a card, in the store.
    function release() {
      clearTimeout(timer);
      listening?.abort();
      listening = null;
      if (source !== null) delete source.dataset['dragging'];
      source = null;
      if (!carrying) return;
      carrying = false;
      if (frame !== null) cancelAnimationFrame(frame);
      frame = null;
      delete root.dataset['pointerDrag'];
      hideGhost();
      dragStore.end();
    }

    function retarget(x: number, y: number) {
      const column = columnAt(x, y);
      dragStore.hover(column !== null && dragStore.accepts(column) ? column : null);
    }

    function hoverAt(x: number, y: number) {
      placeGhost(x, y);
      retarget(x, y);
    }

    // Scrolls the board sideways and the column under the finger; true when either moved.
    function scrollEdges(): boolean {
      const { x, y } = finger;
      const bounds = root.getBoundingClientRect();
      const sideways = scrollAtEdge(root, 'x', x, bounds.left, bounds.right);
      const column = sectionAt(x, y);
      if (column === null) return sideways;
      const box = column.getBoundingClientRect();
      return scrollAtEdge(column, 'y', y, box.top, box.bottom) || sideways;
    }

    // One frame of edge scrolling; it asks for the next only while the board still moved.
    function tick() {
      frame = null;
      if (!scrollEdges()) return;
      retarget(finger.x, finger.y);
      frame = requestAnimationFrame(tick);
    }

    function startScrolling() {
      if (carrying && frame === null) frame = requestAnimationFrame(tick);
    }

    function onHold(key: string, element: HTMLElement, x: number, y: number) {
      if (!gesture.hold()) return;
      const { cardOf, groupOf, heldBy } = latest();
      const card = cardOf(key);
      const held = heldBy(key);
      if (held !== undefined || card === undefined) {
        gesture.reset();
        release();
        if (held !== undefined) tellHeld(held, key);
        return;
      }
      carrying = true;
      source = element;
      element.dataset['dragging'] = 'true';
      root.dataset['pointerDrag'] = 'true';
      dragStore.start(card, groupOf(card));
      showGhost(x, y);
      startScrolling();
    }

    function onLift(x: number, y: number) {
      const column = columnAt(x, y);
      const card = dragStore.current();
      const group = dragStore.group();
      const accepted = column !== null && dragStore.accepts(column);
      release();
      if (accepted && card !== null) latest().drop(card, column, group);
    }

    function onPointerDown(event: PointerEvent) {
      swallowClick = false;
      if (event.pointerType !== 'touch' || !event.isPrimary || event.button !== 0) return;
      gesture.reset();
      release();
      const target = event.target;
      if (!(target instanceof Element) || target.closest(OWN_TOUCH) !== null) return;
      const element = target.closest<HTMLElement>('article[data-key]');
      const key = element?.dataset['key'];
      if (element === null || key === undefined) return;
      // a card that is neither draggable nor held by a run is being edited
      const draggable = element.getAttribute('draggable') === 'true';
      if (!draggable && latest().heldBy(key) === undefined) return;
      const { pointerId } = event;
      finger.x = event.clientX;
      finger.y = event.clientY;
      gesture.down(pointerId, finger.x, finger.y);
      timer = setTimeout(() => {
        onHold(key, element, finger.x, finger.y);
      }, TOUCH_HOLD_MS);
      const controller = new AbortController();
      listening = controller;
      const { signal } = controller;
      window.addEventListener(
        'pointermove',
        (move) => {
          if (!gesture.owns(move.pointerId)) return;
          finger.x = move.clientX;
          finger.y = move.clientY;
          if (gesture.move(move.pointerId, finger.x, finger.y)) {
            clearTimeout(timer);
          } else if (gesture.phase === 'active') {
            hoverAt(finger.x, finger.y);
            startScrolling();
          }
        },
        { signal },
      );
      window.addEventListener(
        'pointerup',
        (lift) => {
          if (!gesture.owns(lift.pointerId)) return;
          const end = gesture.up(lift.pointerId);
          if (end === 'drop') {
            swallowClick = true;
            onLift(lift.clientX, lift.clientY);
          } else {
            release();
          }
        },
        { signal },
      );
      window.addEventListener(
        'pointercancel',
        (cancel) => {
          if (!gesture.owns(cancel.pointerId)) return;
          swallowClick = gesture.cancel(cancel.pointerId);
          release();
        },
        { signal },
      );
      window.addEventListener(
        'keydown',
        (press) => {
          if (press.key !== 'Escape') return;
          swallowClick = gesture.reset();
          release();
        },
        { signal },
      );
    }

    // Registered once and not passive: a touch that began without it cannot be stopped later.
    function onTouchMove(event: TouchEvent) {
      if (gesture.phase === 'active' && event.cancelable) event.preventDefault();
    }
    function touching() {
      return gesture.phase === 'pressed' || gesture.phase === 'active';
    }
    // The browser would start its own drag on the same long press; the card must not hear it.
    function stopNativeDrag(event: Event) {
      if (!touching()) return;
      event.preventDefault();
      event.stopPropagation();
    }
    function stopMenu(event: Event) {
      if (touching()) event.preventDefault();
    }
    function onClick(event: MouseEvent) {
      if (!swallowClick) return;
      swallowClick = false;
      event.stopPropagation();
      event.preventDefault();
    }

    board.addEventListener('pointerdown', onPointerDown);
    board.addEventListener('touchmove', onTouchMove, { passive: false });
    board.addEventListener('dragstart', stopNativeDrag, true);
    board.addEventListener('contextmenu', stopMenu, true);
    board.addEventListener('click', onClick, true);
    return () => {
      board.removeEventListener('pointerdown', onPointerDown);
      board.removeEventListener('touchmove', onTouchMove);
      board.removeEventListener('dragstart', stopNativeDrag, true);
      board.removeEventListener('contextmenu', stopMenu, true);
      board.removeEventListener('click', onClick, true);
      gesture.reset();
      release();
    };
  }, [board]);
}
