import {
  useEffect,
  useId,
  useRef,
  useState,
  type KeyboardEvent,
  type ReactNode,
  type SubmitEvent,
} from 'react';
import { createPortal } from 'react-dom';
import { focusTransient } from '../lib/focus';
import { PlainButton } from './Button';
import { useSlotted } from './useSlotted';
import './dialog.css';

const FOCUSABLE = [
  'a[href]',
  'button:not([disabled])',
  'input:not([disabled])',
  'select:not([disabled])',
  'textarea:not([disabled])',
  '[tabindex]:not([tabindex="-1"])',
].join(',');

function focusables(node: HTMLElement): HTMLElement[] {
  return Array.from(node.querySelectorAll<HTMLElement>(FOCUSABLE));
}

// Every form of this component carries the attribute, so a closing one finds the dialog below it.
const MODALS = '[data-modal]';

// The part of the page around an opener; it takes the focus when the opener cannot.
const REGION = 'section, [role="region"]';

// Hidden and inert controls cannot take the focus.
function usable(node: HTMLElement): boolean {
  if (node.closest('[inert]')) return false;
  return typeof node.checkVisibility !== 'function' || node.checkVisibility();
}

// The first enabled control after the opener, else the region itself.
function focusAround(opener: HTMLElement, region: HTMLElement | null) {
  if (!region?.isConnected) return;
  const after = opener.isConnected
    ? focusables(region).find(
        (item) =>
          opener.compareDocumentPosition(item) & Node.DOCUMENT_POSITION_FOLLOWING && usable(item),
      )
    : undefined;
  if (after) after.focus();
  else focusTransient(region);
}

// Whether a dialog of this component holds the page right now.
export function isModalOpen(): boolean {
  return document.querySelector(MODALS) !== null;
}

export interface DialogProps {
  labelledBy: string;
  describedBy?: string;
  role?: 'dialog' | 'alertdialog';
  onEscape: () => void;
  onSubmit: (event: SubmitEvent<HTMLFormElement>) => void;
  size?: 'sm' | 'md' | 'lg';
  className?: string;
  // The inside never goes through the slot Dialog of a theme.
  plain?: boolean;
  // A press and release both on the backdrop; a drag out of the dialog keeps it open.
  onBackdrop?: () => void;
  backdropDirty?: boolean;
  backdropPending?: boolean;
  children: ReactNode;
}

// Dialog form over the page: focus moves in on open, stays inside on Tab and returns on close.
export function Dialog({
  labelledBy,
  describedBy,
  role = 'dialog',
  onEscape,
  onSubmit,
  size = 'md',
  className = 'panel db-modal',
  plain = false,
  onBackdrop = onEscape,
  backdropDirty = false,
  backdropPending = false,
  children,
}: DialogProps) {
  const ref = useRef<HTMLFormElement>(null);
  // read while rendering: a field with autofocus inside takes the focus before any effect runs
  const [opener] = useState(() => document.activeElement);
  const [region] = useState(() =>
    opener instanceof HTMLElement ? opener.closest<HTMLElement>(REGION) : null,
  );
  const pressedOnBackdrop = useRef(false);
  const [confirming, setConfirming] = useState(false);
  const confirmTitle = useId();
  // the theme styles only the visible shell; role, focus and Escape stay here
  const slotted = useSlotted('Dialog', { labelledBy, role, className, children }, children);
  const content = plain ? children : slotted.node;
  const replaced = !plain && slotted.replaced;

  useEffect(() => {
    const node = ref.current;
    // a field with autofocus took the focus while mounting
    if (node && !node.contains(document.activeElement)) (focusables(node)[0] ?? node).focus();
    return () => {
      // the body is what a disabled or removed button leaves focused: no opener to go back to
      if (opener instanceof HTMLElement && opener.isConnected && opener !== document.body) {
        opener.focus();
        // a disabled opener cannot take it: the dialog below does
        if (document.activeElement === opener) return;
      }
      // the opening button is gone: the dialog below, if any, takes the focus
      const below = Array.from(document.querySelectorAll<HTMLElement>(MODALS))
        .filter((other) => other !== node)
        .at(-1);
      if (below) {
        below.focus();
        return;
      }
      // a parent's timer that restores the focus, or a control that took it, goes first
      setTimeout(() => {
        requestAnimationFrame(() => {
          const active = document.activeElement;
          if (active && active !== document.body) return;
          // a dialog opened since then keeps the page
          if (isModalOpen()) return;
          if (opener instanceof HTMLElement && opener !== document.body) {
            focusAround(opener, region);
          }
        });
      }, 0);
    };
  }, [opener, region]);

  useEffect(() => {
    const node = ref.current;
    if (!node) return;
    // only the dialog that held the focus takes it back, never one behind another
    let owned = node.contains(document.activeElement);
    function keep() {
      if (!node?.isConnected) return;
      const active = document.activeElement;
      const stranded =
        active instanceof HTMLElement && node.contains(active) && active.matches(':disabled');
      const dropped = owned && (!active || active === document.body);
      if (stranded || dropped) node.focus();
    }
    // focus in a popover or toast keeps it; only another modal takes it
    const entered = (event: FocusEvent) => {
      const target = event.target;
      owned =
        target instanceof Element && (node.contains(target) || (owned && !target.closest(MODALS)));
    };
    document.addEventListener('focusin', entered);
    // a task later: while the browser moves the focus between two controls it rests on the body
    let timer: ReturnType<typeof setTimeout> | undefined;
    const soon = () => {
      clearTimeout(timer);
      timer = setTimeout(keep, 0);
    };
    const watch = new MutationObserver(soon);
    watch.observe(node, {
      subtree: true,
      childList: true,
      attributes: true,
      attributeFilter: ['disabled'],
    });
    node.addEventListener('focusout', soon);
    return () => {
      clearTimeout(timer);
      watch.disconnect();
      document.removeEventListener('focusin', entered);
      node.removeEventListener('focusout', soon);
    };
  }, []);

  function dismissBackdrop() {
    if (backdropPending || confirming) return;
    if (!backdropDirty) {
      onBackdrop();
      return;
    }
    setConfirming(true);
  }

  function keepEditing() {
    setConfirming(false);
  }

  function onKeyDown(event: KeyboardEvent<HTMLFormElement>) {
    const node = ref.current;
    if (!node) return;
    if (event.key === 'Escape') {
      // the ticket panel below closes on Escape too
      event.stopPropagation();
      onEscape();
      return;
    }
    // a dialog opened from this one bubbles its keys here through the portal
    if (event.key !== 'Tab' || !node.contains(document.activeElement)) return;
    const items = focusables(node);
    const first = items[0];
    const last = items.at(-1);
    if (!first || !last) {
      // nothing to move to: the dialog keeps the focus
      event.preventDefault();
      return;
    }
    if (document.activeElement === node) {
      // the dialog itself holds the focus: the tab order starts inside it
      event.preventDefault();
      (event.shiftKey ? last : first).focus();
    } else if (event.shiftKey && document.activeElement === first) {
      event.preventDefault();
      last.focus();
    } else if (!event.shiftKey && document.activeElement === last) {
      event.preventDefault();
      first.focus();
    }
  }

  const dialog = createPortal(
    <div
      className="db-modal-backdrop"
      onPointerDown={(event) => {
        pressedOnBackdrop.current = event.target === event.currentTarget;
        if (pressedOnBackdrop.current) event.preventDefault();
      }}
      onPointerUp={(event) => {
        if (event.target !== event.currentTarget) pressedOnBackdrop.current = false;
      }}
      onPointerCancel={() => {
        pressedOnBackdrop.current = false;
      }}
      onClick={(event) => {
        const pressed = pressedOnBackdrop.current;
        pressedOnBackdrop.current = false;
        if (pressed && event.target === event.currentTarget) dismissBackdrop();
      }}
    >
      <form
        ref={ref}
        role={role}
        aria-modal="true"
        data-modal=""
        aria-labelledby={labelledBy}
        aria-describedby={describedBy}
        tabIndex={-1}
        className={className}
        data-size={size}
        data-slot={replaced ? 'Dialog' : undefined}
        onKeyDown={onKeyDown}
        onSubmit={(event) => {
          // the portal keeps React bubbling: a form around the opener must not submit too
          event.stopPropagation();
          onSubmit(event);
        }}
      >
        {content}
      </form>
    </div>,
    document.body,
  );
  return (
    <>
      {dialog}
      {confirming && (
        <Dialog
          labelledBy={confirmTitle}
          role="alertdialog"
          className="panel db-dialog"
          plain
          onEscape={keepEditing}
          onSubmit={(event) => {
            event.preventDefault();
            onBackdrop();
          }}
        >
          <strong id={confirmTitle}>Discard input?</strong>
          <div className="actions">
            <PlainButton type="submit" variant="danger">
              Discard
            </PlainButton>
            <PlainButton type="button" autoFocus onClick={keepEditing}>
              Keep editing
            </PlainButton>
          </div>
        </Dialog>
      )}
    </>
  );
}
