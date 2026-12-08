import type { SettingsState, ThemeSettings, ThemeSettingsState } from '@nullradix/theme-sdk';
import { useQuery, useQueryClient } from '@tanstack/react-query';
import { useCallback, useMemo, useRef } from 'react';
import {
  DENSITIES,
  useInterfaceSettings,
  useUpdateInterface,
  type InterfacePatch,
} from '../../shared/lib/interfaceSettings';
import { isThemeMode } from '../../shared/lib/theme';
import { resolveThemeSettings, type ThemeSettingValue } from '../../shared/lib/themeSettings';
import {
  themeSettingsQuery,
  themesQuery,
  useChooseTheme,
  useSaveThemeSettings,
} from '../../shared/query/themes';
import { useTheme } from '../../shared/ui/ThemeProvider';

// The user settings; a theme may not choose an installed theme or turn the usage reading on.
export function useHostSettings(): SettingsState {
  const themes = useQuery(themesQuery());
  const interfaceSettings = useInterfaceSettings();
  const { mutateAsync: choose } = useChooseTheme();
  const updateInterface = useUpdateInterface();
  const active = themes.data?.active;
  const { density, claudeUsage } = interfaceSettings;
  const update = useCallback(
    async (patch: Partial<ThemeSettings>) => {
      const theme: unknown = patch.theme;
      const wantedDensity: unknown = patch.density;
      const wantedUsage: unknown = patch.claudeUsage;
      if (theme !== undefined && !isThemeMode(theme)) {
        throw new Error('A theme can switch only to nullradix, light, dark or system.');
      }
      const saved: InterfacePatch = {};
      if (wantedDensity !== undefined) {
        const chosen = DENSITIES.find((value) => value === wantedDensity);
        if (chosen === undefined) throw new Error('The density is comfortable or compact.');
        saved.density = chosen;
      }
      if (wantedUsage === true) {
        throw new Error('Only you can turn the usage limits on, in Settings under Usage.');
      }
      if (wantedUsage === false) saved.claudeUsage = false;
      else if (wantedUsage !== undefined) throw new Error('claudeUsage is true or false.');
      if (theme !== undefined) await choose(theme);
      if (Object.keys(saved).length === 0) return;
      await new Promise<void>((resolve, reject) => {
        updateInterface(saved, { onSuccess: resolve, onError: reject });
      });
    },
    [choose, updateInterface],
  );
  const values = useMemo(
    () => (active === undefined ? null : { theme: active, density, claudeUsage }),
    [active, density, claudeUsage],
  );
  return useMemo(() => ({ values, loading: values === null, update }), [values, update]);
}

// The values of the settings the manifest of the shown theme declares; saves go one after another.
export function useHostThemeSettings(active: boolean): ThemeSettingsState {
  const { mode, installed } = useTheme();
  const queryClient = useQueryClient();
  const specs = useMemo(
    () => installed.find((theme) => theme.id === mode)?.settings ?? [],
    [installed, mode],
  );
  const stored = useQuery({
    ...themeSettingsQuery(mode),
    enabled: active && specs.length > 0,
  });
  const { mutateAsync: save } = useSaveThemeSettings(mode);
  const queue = useRef<Promise<unknown>>(Promise.resolve());

  const values = useMemo(
    () => resolveThemeSettings(specs, stored.data?.values ?? {}),
    [specs, stored.data],
  );
  const set = useCallback(
    (key: string, value: boolean | string) => {
      const run = async () => {
        if (!specs.some((spec) => spec.key === key)) {
          throw new Error(`The theme declares no setting "${key}".`);
        }
        const current = await queryClient.query(themeSettingsQuery(mode));
        const next: Record<string, ThemeSettingValue> = { ...current.values, [key]: value };
        await save({ values: next, version: current.version });
      };
      const done = queue.current.then(run, run);
      queue.current = done.catch(() => undefined);
      return done;
    },
    [mode, queryClient, save, specs],
  );
  return useMemo(
    () => ({ values, loading: specs.length > 0 && stored.data === undefined, set }),
    [values, specs.length, stored.data, set],
  );
}
