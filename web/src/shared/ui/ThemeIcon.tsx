import type { IconName, NavIconName } from '@nullradix/theme-sdk';
import { useLayoutEffect, useRef, useState, type ComponentType, type ReactNode } from 'react';
import { SlotBoundary } from './SlotBoundary';
import { useSlotTheme } from './useSlot';

// A core icon the slot Icon may replace; the children are the built-in one.
export function ThemeIcon({ name, children = null }: { name: IconName; children?: ReactNode }) {
  const theme = useSlotTheme();
  const Custom = theme?.slots.Icon;
  if (!theme || !Custom) return <>{children}</>;
  return (
    <SlotBoundary fallback={children} themeId={theme.id} where="the slot Icon">
      <Custom name={name} />
    </SlotBoundary>
  );
}

// The theme icon; where it draws nothing, such as for an unknown name, the built-in one shows.
function ThemeNavIcon({
  Custom,
  name,
  children,
}: {
  Custom: ComponentType<{ name: NavIconName }>;
  name: NavIconName;
  children: ReactNode;
}) {
  const box = useRef<HTMLSpanElement>(null);
  const [empty, setEmpty] = useState(false);
  useLayoutEffect(() => {
    setEmpty(box.current !== null && box.current.childNodes.length === 0);
  }, [Custom, name]);
  return (
    <>
      <span ref={box} style={{ display: 'contents' }}>
        <Custom name={name} />
      </span>
      {empty && children}
    </>
  );
}

// An icon of the main navigation the slot NavIcon may replace.
export function NavIcon({ name, children = null }: { name: NavIconName; children?: ReactNode }) {
  const theme = useSlotTheme();
  const Custom = theme?.slots.NavIcon;
  if (!theme || !Custom) return <>{children}</>;
  return (
    <SlotBoundary fallback={children} themeId={theme.id} where="the slot NavIcon">
      <ThemeNavIcon Custom={Custom} name={name}>
        {children}
      </ThemeNavIcon>
    </SlotBoundary>
  );
}
