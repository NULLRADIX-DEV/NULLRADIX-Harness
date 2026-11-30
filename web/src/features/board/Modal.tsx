import {
  useEffect,
  useRef,
  useState,
  type KeyboardEvent,
  type ReactNode,
  type SubmitEvent,
} from 'react';
import { createPortal } from 'react-dom';
import { useSlotted } from '../../shared/ui/useSlotted';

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

// Whether a dialog of this component holds the page right now.
export function isModalOpen(): boolean {
  return document.querySelector(MODALS) !== null;
}

export interface ModalProps {
  labelledBy: string;
  describedBy?: string;
  role?: 'dialog' | 'alertdialog';
  onEscape: () => void;
  onSubmit: (event: SubmitEvent<HTMLFormElement>) => void;
  className?: string;
  // The inside never goes through the slot Dialog of a theme.
  plain?: boolean;
  // A press and release both on the backdrop; a drag out of the dialog keeps it open.
  onBackdrop?: () => void;
  children: ReactNode;
}

// Modal form over the page: focus moves in on open, stays inside on Tab and returns on close.
export function Modal({
  labelledBy,
  describedBy,
  role = 'dialog',
  onEscape,
  onSubmit,
  className = 'panel db-modal',
  plain = false,
  onBackdrop,
  children,
}: ModalProps) {
  const ref = useRef<HTMLFormElement>(null);
  // read while rendering: a field with autofocus inside takes the focus before any effect runs
  const [opener] = useState(() => document.activeElement);
  const pressedOnBackdrop = useRef(false);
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
        return;
      }
      // the opening button is gone: the dialog below, if any, takes the focus
      const below = Array.from(document.querySelectorAll<HTMLElement>(MODALS))
        .filter((other) => other !== node)
        .at(-1);
      below?.focus();
    };
  }, [opener]);

  function onKeyDown(event: KeyboardEvent<HTMLFormElement>) {
    const node = ref.current;
    if (!node) return;
    if (event.key === 'Escape') {
      // the ticket panel below closes on Escape too
      event.stopPropagation();
      onEscape();
      return;
    }
    if (event.key !== 'Tab') return;
    const items = focusables(node);
    const first = items[0];
    const last = items.at(-1);
    if (!first || !last) return;
    if (event.shiftKey && document.activeElement === first) {
      event.preventDefault();
      last.focus();
    } else if (!event.shiftKey && document.activeElement === last) {
      event.preventDefault();
      first.focus();
    }
  }

  return createPortal(
    <div
      className="db-modal-backdrop"
      onPointerDown={(event) => {
        pressedOnBackdrop.current = event.target === event.currentTarget;
      }}
      onClick={(event) => {
        const pressed = pressedOnBackdrop.current;
        pressedOnBackdrop.current = false;
        if (onBackdrop && pressed && event.target === event.currentTarget) onBackdrop();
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
}
