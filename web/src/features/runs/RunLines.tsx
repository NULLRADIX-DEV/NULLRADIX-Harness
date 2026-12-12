import { useVirtualizer } from '@tanstack/react-virtual';
import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
  useSyncExternalStore,
  type KeyboardEvent,
  type RefObject,
  type TouchEvent,
  type WheelEvent,
} from 'react';
import type { OutputLine } from './queries';

// A log of more lines than this draws only the lines in view; a shorter one is plain text.
export const WINDOW_FROM = 5000;
// Used until the line height is read from the styles.
export const LINE_ESTIMATE = 18;
const OVERSCAN = 20;
// Within this many pixels of the end the view counts as following the newest line.
const FOLLOW_SLACK = 24;

interface Lines {
  lines: readonly OutputLine[];
  count: number;
}

interface Placement extends Lines {
  scroller: HTMLDivElement | null;
  following: RefObject<boolean>;
  // the line at the top of the plain log, kept for the switch to the window
  anchor: RefObject<number | null>;
}

function lineClass(line: OutputLine): string {
  return line.stream === 'stderr' ? 'run-line stderr' : 'run-line';
}

// Every line is in the page, so find, select all and screen readers see the whole log.
function PlainLines({ lines, count }: Lines) {
  return (
    <div className="run-lines-list">
      {lines.slice(0, count).map((line) => (
        <div key={line.seq} className={lineClass(line)}>
          {line.text}
        </div>
      ))}
    </div>
  );
}

// A length of the styles of the log box in pixels; it changes with the font scale and the theme.
function useStyleLength(
  scroller: HTMLDivElement | null,
  property: 'lineHeight' | 'paddingTop',
  fallback: number,
): number {
  const subscribe = useCallback(
    (onChange: () => void) => {
      if (!scroller) return () => undefined;
      // the font scale is a data attribute of the root element
      const changes = new MutationObserver(onChange);
      changes.observe(document.documentElement, { attributes: true });
      // a theme or snippet stylesheet that arrives later changes the styles too
      const sheets = new MutationObserver(onChange);
      sheets.observe(document.head, {
        childList: true,
        subtree: true,
        characterData: true,
        attributes: true,
      });
      const loaded = (event: Event) => {
        if (event.target instanceof HTMLLinkElement) onChange();
      };
      document.addEventListener('load', loaded, true);
      return () => {
        changes.disconnect();
        sheets.disconnect();
        document.removeEventListener('load', loaded, true);
      };
    },
    [scroller],
  );
  const read = useCallback(() => {
    const value = scroller ? Number.parseFloat(getComputedStyle(scroller)[property]) : Number.NaN;
    return Number.isFinite(value) ? value : fallback;
  }, [scroller, property, fallback]);
  return useSyncExternalStore(subscribe, read, () => fallback);
}

// Draws only the lines in view, placed inline so a theme cannot move them out of their slot.
function WindowedLines({ lines, count, scroller, following, anchor }: Placement) {
  const lineHeight = useStyleLength(scroller, 'lineHeight', LINE_ESTIMATE);
  const top = useStyleLength(scroller, 'paddingTop', 0);
  // an index never changes its line: lines are only appended
  const getItemKey = useCallback((index: number) => lines[index]?.seq ?? index, [lines]);
  const estimateSize = useCallback(() => lineHeight, [lineHeight]);
  // eslint-disable-next-line react-hooks/incompatible-library -- no React Compiler in this build
  const virtualizer = useVirtualizer({
    count,
    getScrollElement: () => scroller,
    // the plain view may have been scrolled before the window took over
    initialOffset: () => scroller?.scrollTop ?? 0,
    estimateSize,
    overscan: OVERSCAN,
    getItemKey,
    scrollMargin: top,
    anchorTo: 'end',
    scrollEndThreshold: FOLLOW_SLACK,
  });

  // lines are measured as drawn; a new line height or width makes every earlier size stale
  const frame = useRef(0);
  const remeasure = useCallback(() => {
    virtualizer.measure();
    // drawn lines keep their size unless it changes again, so measure them after the drop
    cancelAnimationFrame(frame.current);
    frame.current = requestAnimationFrame(() => {
      scroller?.querySelectorAll('[data-index]').forEach((row) => {
        virtualizer.measureElement(row);
      });
    });
  }, [virtualizer, scroller]);
  useEffect(
    () => () => {
      cancelAnimationFrame(frame.current);
    },
    [],
  );
  useLayoutEffect(() => {
    remeasure();
  }, [remeasure, lineHeight]);
  useEffect(() => {
    if (!scroller) return;
    let width = scroller.clientWidth;
    const observer = new ResizeObserver(() => {
      if (scroller.clientWidth === width) return;
      width = scroller.clientWidth;
      remeasure();
    });
    observer.observe(scroller);
    return () => {
      observer.disconnect();
    };
  }, [scroller, remeasure]);

  // A reader who scrolled up in the plain log is put back on their line, still not following.
  useLayoutEffect(() => {
    const line = anchor.current;
    anchor.current = null;
    if (scroller && !following.current && line !== null) {
      virtualizer.scrollToIndex(line, { align: 'start' });
    }
  }, [scroller, anchor, following, virtualizer]);

  // the reader's own scrolling decides; the library's follow gives up when a page lands mid-scroll
  const total = virtualizer.getTotalSize();
  useLayoutEffect(() => {
    if (scroller && following.current) virtualizer.scrollToEnd();
  }, [scroller, following, virtualizer, count, total]);

  return (
    <div
      className="run-lines-list"
      role="list"
      style={{ position: 'relative', height: virtualizer.getTotalSize() }}
    >
      {virtualizer.getVirtualItems().map((item) => {
        const line = lines[item.index];
        if (line === undefined) return null;
        return (
          <div
            key={item.key}
            ref={virtualizer.measureElement}
            role="listitem"
            aria-posinset={item.index + 1}
            aria-setsize={count}
            data-index={item.index}
            className={lineClass(line)}
            style={{
              position: 'absolute',
              top: 0,
              left: 0,
              width: '100%',
              transform: `translateY(${String(item.start - top)}px)`,
            }}
          >
            {line.text}
          </div>
        );
      })}
    </div>
  );
}

function distanceFromEnd(scroller: HTMLDivElement): number {
  return scroller.scrollHeight - scroller.scrollTop - scroller.clientHeight;
}

// The line at the top of the plain log, found by halving the lines.
function lineAtTop(scroller: HTMLDivElement): number {
  const rows = scroller.firstElementChild?.children;
  const edge = scroller.getBoundingClientRect().top;
  let low = 0;
  let high = Math.max((rows?.length ?? 0) - 1, 0);
  while (low < high) {
    const middle = (low + high) >> 1;
    if ((rows?.[middle]?.getBoundingClientRect().bottom ?? 0) > edge) high = middle;
    else low = middle + 1;
  }
  return low;
}

// Shows the first `count` of `lines`; none is ever dropped, a long log is only drawn in part.
export function RunLines({ lines, count, label }: Lines & { label: string }) {
  const [scroller, setScroller] = useState<HTMLDivElement | null>(null);
  const element = useRef<HTMLDivElement | null>(null);
  const following = useRef(true);
  const lastTop = useRef(0);
  const touchY = useRef(0);
  const anchor = useRef<number | null>(null);
  const windowed = count > WINDOW_FROM;
  const attach = useCallback((node: HTMLDivElement | null) => {
    element.current = node;
    setScroller(node);
  }, []);

  // a plain log stays at its end until the reader scrolls away; the window keeps its own
  useLayoutEffect(() => {
    const node = element.current;
    if (!windowed && node && following.current) node.scrollTop = node.scrollHeight;
  }, [windowed, count]);

  // Only scrolling up leaves the end; a page that stretches the list first must not count.
  function onScroll() {
    if (!scroller) return;
    const top = scroller.scrollTop;
    const away = distanceFromEnd(scroller);
    // a step up inside the slack is no return to the end, nor is a clamp when the window takes over
    if (away < FOLLOW_SLACK) {
      if (top >= lastTop.current) following.current = true;
    } else if (top < lastTop.current) following.current = false;
    lastTop.current = top;
    if (!windowed) anchor.current = following.current ? null : lineAtTop(scroller);
  }

  // The scroll event of an upward move comes after the next page; the move itself stops following.
  function leave() {
    if (scroller && scroller.scrollTop > 0) following.current = false;
  }
  function onWheel(event: WheelEvent) {
    if (event.deltaY < 0) leave();
  }
  function onTouchStart(event: TouchEvent) {
    touchY.current = event.touches[0]?.clientY ?? 0;
  }
  function onTouchMove(event: TouchEvent) {
    const y = event.touches[0]?.clientY ?? 0;
    // the finger moves down while the text moves down: the view goes up
    if (y > touchY.current) leave();
    touchY.current = y;
  }
  function onKeyDown(event: KeyboardEvent) {
    if (event.key === 'ArrowUp' || event.key === 'PageUp' || event.key === 'Home') leave();
  }

  const placement = { lines, count, scroller, following, anchor };
  return (
    <div
      ref={attach}
      className="run-lines"
      role="log"
      aria-live="off"
      tabIndex={0}
      aria-label={label}
      aria-description={windowed ? `${String(count)} lines` : undefined}
      onScroll={onScroll}
      onWheel={onWheel}
      onTouchStart={onTouchStart}
      onTouchMove={onTouchMove}
      onKeyDown={onKeyDown}
    >
      {windowed ? <WindowedLines {...placement} /> : <PlainLines lines={lines} count={count} />}
    </div>
  );
}
