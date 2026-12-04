import { useVirtualizer } from '@tanstack/react-virtual';
import { useState, type ReactNode } from 'react';

// A list longer than this draws only the rows in view; a shorter one is plain.
export const WINDOW_FROM = 60;
const OVERSCAN = 8;

interface WindowedListProps<T> {
  items: readonly T[];
  itemKey: (item: T, index: number) => string;
  // the height of a row in pixels before it is measured
  estimate: number;
  label: string;
  renderItem: (item: T, index: number) => ReactNode;
  className?: string;
}

function PlainList<T>({ items, itemKey, label, renderItem, className }: WindowedListProps<T>) {
  return (
    <ul className={className ? `cm-list ${className}` : 'cm-list'} aria-label={label}>
      {items.map((item, index) => (
        <li key={itemKey(item, index)}>{renderItem(item, index)}</li>
      ))}
    </ul>
  );
}

function Window<T>({
  items,
  itemKey,
  estimate,
  label,
  renderItem,
  className,
}: WindowedListProps<T>) {
  const [scroller, setScroller] = useState<HTMLDivElement | null>(null);
  // eslint-disable-next-line react-hooks/incompatible-library -- no React Compiler in this build
  const virtualizer = useVirtualizer({
    count: items.length,
    getScrollElement: () => scroller,
    estimateSize: () => estimate,
    overscan: OVERSCAN,
    getItemKey: (index) => {
      const item = items[index];
      return item === undefined ? index : itemKey(item, index);
    },
  });
  return (
    <div ref={setScroller} className="cm-window" data-windowed="true">
      <ul
        className={className ? `cm-list ${className}` : 'cm-list'}
        aria-label={label}
        style={{ height: virtualizer.getTotalSize(), position: 'relative' }}
      >
        {virtualizer.getVirtualItems().map((slot) => {
          const item = items[slot.index];
          if (item === undefined) return null;
          return (
            <li
              key={slot.key}
              ref={virtualizer.measureElement}
              data-index={slot.index}
              aria-setsize={items.length}
              aria-posinset={slot.index + 1}
              style={{
                position: 'absolute',
                top: 0,
                left: 0,
                width: '100%',
                transform: `translateY(${String(slot.start)}px)`,
              }}
            >
              {renderItem(item, slot.index)}
            </li>
          );
        })}
      </ul>
    </div>
  );
}

// Rows of a list: all of them while the list is short, the ones in view once it is long.
export function WindowedList<T>(props: WindowedListProps<T>) {
  return props.items.length > WINDOW_FROM ? <Window {...props} /> : <PlainList {...props} />;
}
