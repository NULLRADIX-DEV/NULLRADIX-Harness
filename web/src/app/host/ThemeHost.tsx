import { ThemeHostProvider, type ShellParts, type ThemeHost } from '@nullradix/theme-sdk';
import { useCallback, useMemo, type ReactNode } from 'react';
import { useNavigate } from 'react-router';
import { useSlotTheme } from '../../shared/ui/useSlot';
import { appPathOf } from './appPath';
import { useHostBoards } from './hostBoards';
import { useHostNav } from './hostNav';
import { useHostColorScheme } from './hostScheme';
import { useHostSettings, useHostThemeSettings } from './hostSettings';
import { useHostUsage } from './hostUsage';

// What theme code may use of the app; values read the query cache and show live changes.
export function NullradixThemeHost({
  parts,
  openSearch,
  children,
}: {
  parts: ShellParts;
  openSearch: () => void;
  children: ReactNode;
}) {
  // nothing is fetched for the host while no theme code is shown
  const active = useSlotTheme() !== undefined;
  const routerNavigate = useNavigate();
  const nav = useHostNav();
  const boards = useHostBoards(active);
  const usage = useHostUsage(active);
  const settings = useHostSettings();
  const themeSettings = useHostThemeSettings(active);
  const colorScheme = useHostColorScheme();
  // A route the router rejects must end here and not as an unhandled error.
  const navigate = useCallback(
    (to: string) => {
      const path = appPathOf(to);
      if (path === null) return;
      Promise.resolve(routerNavigate(path)).catch(() => undefined);
    },
    [routerNavigate],
  );
  const host = useMemo<ThemeHost>(
    () => ({
      nav,
      boards,
      usage,
      settings,
      themeSettings,
      colorScheme,
      navigate,
      openSearch,
      parts,
    }),
    [nav, boards, usage, settings, themeSettings, colorScheme, navigate, openSearch, parts],
  );
  return <ThemeHostProvider value={host}>{children}</ThemeHostProvider>;
}
