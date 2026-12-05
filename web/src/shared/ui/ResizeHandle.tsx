import { useEffect, useRef, type KeyboardEvent, type PointerEvent } from 'react';
import './resizeHandle.css';

const STEP = 16;
const BIG_STEP = 64;

export interface ResizeHandleProps {
  label: string;
  // 1: the element grows when the pointer moves right; -1: when it moves left
  grow: 1 | -1;
  // read when a drag or a key press starts
  bounds: () => { min: number; max: number };
  // the stored width; null is the automatic one
  value: number | null;
  measure: () => number;
  // writes the width straight to the DOM while dragging
  onLive: (px: number | null) => void;
  onCommit: (px: number | null) => void;
  className?: string;
}

interface Drag {
  pointerId: number;
  x: number;
  start: number;
  last: number;
  min: number;
  max: number;
  value: number | null;
}

function clamp(px: number, min: number, max: number): number {
  return Math.round(Math.min(max, Math.max(min, px)));
}

// A separator that resizes its neighbour by pointer or keys; Enter or a double click resets it.
export function ResizeHandle({
  label,
  grow,
  bounds,
  value,
  measure,
  onLive,
  onCommit,
  className,
}: ResizeHandleProps) {
  const drag = useRef<Drag | null>(null);
  const stopListening = useRef<(() => void) | null>(null);

  function finish() {
    drag.current = null;
    stopListening.current?.();
    stopListening.current = null;
  }

  function cancel() {
    const current = drag.current;
    if (!current) return;
    finish();
    onLive(current.value);
  }

  useEffect(
    () => () => {
      stopListening.current?.();
    },
    [],
  );

  function onPointerDown(event: PointerEvent<HTMLDivElement>) {
    if (event.button !== 0 || !event.isPrimary) return;
    event.preventDefault();
    const { min, max } = bounds();
    const start = clamp(value ?? measure(), min, max);
    drag.current = {
      pointerId: event.pointerId,
      x: event.clientX,
      start,
      last: start,
      min,
      max,
      value,
    };
    event.currentTarget.setPointerCapture(event.pointerId);
    // Escape ends the drag and never reaches the panel behind it
    const onEscape = (key: globalThis.KeyboardEvent) => {
      if (key.key !== 'Escape') return;
      key.stopImmediatePropagation();
      cancel();
    };
    window.addEventListener('keydown', onEscape, true);
    stopListening.current = () => {
      window.removeEventListener('keydown', onEscape, true);
    };
  }

  function onPointerMove(event: PointerEvent<HTMLDivElement>) {
    const current = drag.current;
    if (current?.pointerId !== event.pointerId) return;
    current.last = clamp(
      current.start + grow * (event.clientX - current.x),
      current.min,
      current.max,
    );
    onLive(current.last);
  }

  function onPointerUp(event: PointerEvent<HTMLDivElement>) {
    const current = drag.current;
    if (current?.pointerId !== event.pointerId) return;
    finish();
    if (current.last === current.start) onLive(current.value);
    else onCommit(current.last);
  }

  function onKeyDown(event: KeyboardEvent<HTMLDivElement>) {
    const step = event.shiftKey ? BIG_STEP : STEP;
    const { min, max } = bounds();
    // a stored width beyond the bounds shows at the bound, so the keys step from there
    const from = clamp(value ?? measure(), min, max);
    let next: number | null;
    if (event.key === 'ArrowRight') next = clamp(from + grow * step, min, max);
    else if (event.key === 'ArrowLeft') next = clamp(from - grow * step, min, max);
    else if (event.key === 'Home') next = min;
    else if (event.key === 'End') next = max;
    else if (event.key === 'Enter') next = null;
    else return;
    event.preventDefault();
    event.stopPropagation();
    if (next !== value) onCommit(next);
  }

  const { min, max } = bounds();
  return (
    <div
      role="separator"
      aria-orientation="vertical"
      aria-label={label}
      aria-valuemin={min}
      aria-valuemax={max}
      aria-valuenow={value === null ? undefined : clamp(value, min, max)}
      aria-valuetext={value === null ? 'Automatic width' : undefined}
      tabIndex={0}
      className={className ? `resize-handle ${className}` : 'resize-handle'}
      onPointerDown={onPointerDown}
      onPointerMove={onPointerMove}
      onPointerUp={onPointerUp}
      onPointerCancel={cancel}
      onLostPointerCapture={cancel}
      onKeyDown={onKeyDown}
      onDoubleClick={() => {
        if (value !== null) onCommit(null);
      }}
    />
  );
}
