import { useVirtualizer } from '@tanstack/react-virtual';
import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
  useSyncExternalStore,
  type RefObject,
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
      return () => {
        changes.disconnect();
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
function WindowedLines({ lines, count, scroller, following }: Placement) {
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
    // a drawn line keeps its size unless it changes again, so measure these once the sizes are dropped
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

// Shows the first `count` of `lines`; none is ever dropped, a long log is only drawn in part.
export function RunLines({ lines, count, label }: Lines & { label: string }) {
  const [scroller, setScroller] = useState<HTMLDivElement | null>(null);
  const element = useRef<HTMLDivElement | null>(null);
  const following = useRef(true);
  const lastTop = useRef(0);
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

  // Only the reader leaves the end by scrolling up; a page that lands before the scroll event
  // arrives stretches the list and must not count as leaving.
  function onScroll() {
    if (!scroller) return;
    const away = scroller.scrollHeight - scroller.scrollTop - scroller.clientHeight;
    if (away < FOLLOW_SLACK) following.current = true;
    else if (scroller.scrollTop < lastTop.current) following.current = false;
    lastTop.current = scroller.scrollTop;
  }

  const placement = { lines, count, scroller, following };
  return (
    <div
      ref={attach}
      className="run-lines"
      role="log"
      aria-live="off"
      tabIndex={0}
      aria-label={windowed ? `${label}, ${String(count)} lines` : label}
      onScroll={onScroll}
    >
      {windowed ? <WindowedLines {...placement} /> : <PlainLines lines={lines} count={count} />}
    </div>
  );
}
