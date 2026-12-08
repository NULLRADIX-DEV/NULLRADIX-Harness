import {
  createContext,
  use,
  useCallback,
  useEffect,
  useEffectEvent,
  useId,
  useMemo,
  useRef,
  useState,
  type ReactNode,
} from 'react';
import { PlainButton } from './Button';
import { CloseIcon } from './icons';
import './toast.css';

export type ToastTone = 'neutral' | 'success' | 'danger';

export interface ToastOptions {
  message: string;
  tone?: ToastTone;
  action?: { label: string; onAction: () => void };
  // Milliseconds; danger toasts stay until closed.
  duration?: number;
  // Runs once when the toast goes away without its action: expiry, close, Escape or displaced.
  onLeave?: () => void;
  // The focus moves to the action when the toast appears, so the keyboard reaches it in time.
  focusAction?: boolean;
}

interface ToastItem extends ToastOptions {
  id: number;
}

const MAX_VISIBLE = 3;
const DEFAULT_DURATION = 5000;
// Toasts with an action such as Undo stay longer, so the action can be reached
const ACTION_DURATION = 8000;

type ToastFn = (options: ToastOptions) => void;

const ToastContext = createContext<ToastFn>(() => undefined);

export function useToast(): ToastFn {
  return use(ToastContext);
}

// Whether an event came from a toast, which belongs to no panel or dialog under it.
export function inToast(event: Event): boolean {
  return event
    .composedPath()
    .some((node) => node instanceof HTMLElement && node.classList.contains('toast-stack'));
}

function ToastCard({
  item,
  onClose,
  onAct,
}: {
  item: ToastItem;
  onClose: () => void;
  onAct: () => void;
}) {
  const { message, tone = 'neutral', action } = item;
  const duration = item.duration ?? (action ? ACTION_DURATION : DEFAULT_DURATION);
  const [paused, setPaused] = useState(false);
  const sticky = tone === 'danger';
  const expire = useEffectEvent(onClose);
  const card = useRef<HTMLDivElement>(null);
  const messageId = useId();
  // our own focus must not pause the toast, or it would never end until the person moves on
  const ownFocus = useRef(false);

  useEffect(() => {
    if (!item.focusAction) return;
    ownFocus.current = true;
    try {
      card.current?.querySelector<HTMLElement>('.toast-action')?.focus();
    } finally {
      ownFocus.current = false;
    }
  }, [item.focusAction]);

  useEffect(() => {
    if (sticky || paused) return;
    const timer = window.setTimeout(expire, duration);
    return () => {
      window.clearTimeout(timer);
    };
  }, [sticky, paused, duration]);

  return (
    <div
      ref={card}
      className="toast"
      data-tone={tone}
      role={tone === 'danger' ? 'alert' : 'status'}
      onMouseEnter={() => {
        setPaused(true);
      }}
      onMouseLeave={() => {
        setPaused(false);
      }}
      onFocus={() => {
        if (!ownFocus.current) setPaused(true);
      }}
      onBlur={() => {
        setPaused(false);
      }}
      onKeyDown={(event) => {
        if (event.key !== 'Escape') return;
        event.stopPropagation();
        onClose();
      }}
    >
      <span className="toast-message" id={messageId}>
        {message}
      </span>
      {action && (
        <PlainButton
          variant="ghost"
          className="toast-action"
          aria-describedby={messageId}
          onClick={() => {
            action.onAction();
            onAct();
          }}
        >
          {action.label}
        </PlainButton>
      )}
      <PlainButton variant="ghost" className="toast-close" aria-label="Dismiss" onClick={onClose}>
        <CloseIcon />
      </PlainButton>
    </div>
  );
}

// Transient results at the bottom of the window; mount once.
export function ToastProvider({ children }: { children: ReactNode }) {
  const [items, setItems] = useState<ToastItem[]>([]);
  // The items as the last call left them; side effects stay out of the state updaters.
  const shown = useRef<ToastItem[]>([]);
  const next = useRef(0);
  const toast = useCallback<ToastFn>((options) => {
    next.current += 1;
    const all = [...shown.current, { ...options, id: next.current }];
    shown.current = all.slice(-MAX_VISIBLE);
    setItems(shown.current);
    for (const displaced of all.slice(0, all.length - shown.current.length)) displaced.onLeave?.();
  }, []);
  // Toasts still shown when the app goes away end like those that expire.
  useEffect(
    () => () => {
      const left = shown.current;
      shown.current = [];
      for (const item of left) item.onLeave?.();
    },
    [],
  );
  const remove = useCallback((id: number, acted: boolean) => {
    const gone = shown.current.find((item) => item.id === id);
    if (gone === undefined) return;
    shown.current = shown.current.filter((item) => item.id !== id);
    setItems(shown.current);
    if (!acted) gone.onLeave?.();
  }, []);
  const stack = useMemo(() => [...items].reverse(), [items]);
  return (
    <ToastContext value={toast}>
      {children}
      <div className="toast-stack">
        {stack.map((item) => (
          <ToastCard
            key={item.id}
            item={item}
            onClose={() => {
              remove(item.id, false);
            }}
            onAct={() => {
              remove(item.id, true);
            }}
          />
        ))}
      </div>
    </ToastContext>
  );
}
