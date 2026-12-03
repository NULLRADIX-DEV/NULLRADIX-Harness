import { useVirtualizer } from '@tanstack/react-virtual';
import { useLayoutEffect, useRef } from 'react';
import type { OutputLine } from './queries';

// A line wraps, so this is only the guess for a line not drawn yet.
export const LINE_ESTIMATE = 18;
const OVERSCAN = 20;
// Within this many pixels of the end the view counts as following the newest line.
const FOLLOW_SLACK = 24;

// Draws only the lines in view of the first `count` of `lines`; none is ever dropped.
export function RunLines({
  lines,
  count,
  label,
}: {
  lines: readonly OutputLine[];
  count: number;
  label: string;
}) {
  const scroller = useRef<HTMLDivElement>(null);
  const following = useRef(true);
  // eslint-disable-next-line react-hooks/incompatible-library -- no React Compiler in this build
  const virtualizer = useVirtualizer({
    count,
    getScrollElement: () => scroller.current,
    estimateSize: () => LINE_ESTIMATE,
    overscan: OVERSCAN,
    getItemKey: (index) => lines[index]?.seq ?? index,
  });
  const total = virtualizer.getTotalSize();

  // new or measured lines grow the list: stay at the end unless the reader scrolled away
  useLayoutEffect(() => {
    const element = scroller.current;
    if (element && following.current) element.scrollTop = element.scrollHeight;
  }, [count, total]);

  function onScroll() {
    const element = scroller.current;
    if (!element) return;
    following.current =
      element.scrollHeight - element.scrollTop - element.clientHeight < FOLLOW_SLACK;
  }

  return (
    <div
      ref={scroller}
      className="run-lines"
      role="log"
      aria-live="off"
      tabIndex={0}
      aria-label={label}
      onScroll={onScroll}
    >
      <div className="run-lines-list" style={{ height: total }}>
        {virtualizer.getVirtualItems().map((item) => {
          const line = lines[item.index];
          if (line === undefined) return null;
          return (
            <div
              key={item.key}
              ref={virtualizer.measureElement}
              data-index={item.index}
              className={line.stream === 'stderr' ? 'run-line stderr' : 'run-line'}
              style={{ transform: `translateY(${String(item.start)}px)` }}
            >
              {line.text}
            </div>
          );
        })}
      </div>
    </div>
  );
}
