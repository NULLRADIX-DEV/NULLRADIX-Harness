import {
  useId,
  useLayoutEffect,
  useRef,
  useState,
  type CSSProperties,
  type KeyboardEvent,
  type ReactNode,
} from 'react';
import './tabs.css';

export interface TabItem<T extends string> {
  id: T;
  label: ReactNode;
}

interface TabsProps<T extends string> {
  label: string;
  tabs: readonly TabItem<T>[];
  value: T;
  onChange: (id: T) => void;
  className?: string;
  panelClassName?: string;
  children: ReactNode;
}

interface Indicator {
  left: number;
  width: number;
}

// Tabs with one panel for the selected tab; arrow keys, Home and End move the selection.
export function Tabs<T extends string>({
  label,
  tabs,
  value,
  onChange,
  className,
  panelClassName,
  children,
}: TabsProps<T>) {
  const base = useId();
  const list = useRef<HTMLDivElement>(null);
  const [indicator, setIndicator] = useState<Indicator | null>(null);
  const index = Math.max(
    0,
    tabs.findIndex((tab) => tab.id === value),
  );
  const selected = tabs[index]?.id;

  useLayoutEffect(() => {
    const node = list.current?.querySelector<HTMLElement>('[aria-selected="true"]');
    if (node) setIndicator({ left: node.offsetLeft, width: node.offsetWidth });
  }, [selected, tabs.length]);

  const move = (event: KeyboardEvent<HTMLDivElement>) => {
    const last = tabs.length - 1;
    const target =
      event.key === 'ArrowRight'
        ? (index + 1) % tabs.length
        : event.key === 'ArrowLeft'
          ? (index + last) % tabs.length
          : event.key === 'Home'
            ? 0
            : event.key === 'End'
              ? last
              : null;
    const next = target === null ? undefined : tabs[target];
    if (!next) return;
    event.preventDefault();
    onChange(next.id);
    list.current?.querySelectorAll<HTMLElement>('[role="tab"]')[target ?? 0]?.focus();
  };

  return (
    <>
      <div
        ref={list}
        role="tablist"
        aria-label={label}
        className={className ? `tabs ${className}` : 'tabs'}
        onKeyDown={move}
      >
        {tabs.map((tab) => (
          <button
            key={tab.id}
            id={`${base}-tab-${tab.id}`}
            type="button"
            role="tab"
            className="tabs-tab"
            aria-selected={tab.id === selected}
            aria-controls={`${base}-panel`}
            tabIndex={tab.id === selected ? 0 : -1}
            onClick={() => {
              onChange(tab.id);
            }}
          >
            {tab.label}
          </button>
        ))}
        {indicator && (
          <span
            className="tabs-indicator"
            aria-hidden="true"
            style={
              {
                '--tab-left': `${String(indicator.left)}px`,
                '--tab-width': `${String(indicator.width)}px`,
              } as CSSProperties
            }
          />
        )}
      </div>
      <div
        id={`${base}-panel`}
        role="tabpanel"
        aria-labelledby={`${base}-tab-${selected ?? ''}`}
        className={panelClassName}
      >
        {children}
      </div>
    </>
  );
}
