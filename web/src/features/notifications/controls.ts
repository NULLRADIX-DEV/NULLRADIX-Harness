import { useCallback, useState } from 'react';
import {
  useNotificationSettings,
  usePatchNotificationSettings,
  type NotificationPatch,
  type NotificationSettings,
} from './queries';

// The groups of settings that show a refusal of their own.
export type SettingsArea = 'delivery' | 'heroImage' | 'events' | 'quietHours';

export interface NotificationControls {
  settings: NotificationSettings;
  // controls stay locked until the daemon has answered once
  ready: boolean;
  loadFailed: boolean;
  // saves at once on screen; a refusal puts the fields back and is kept for the area
  save: (area: SettingsArea, patch: NotificationPatch) => void;
  problemOf: (area: SettingsArea) => unknown;
  forget: (area: SettingsArea) => void;
}

// The notification settings for a settings page, with the refusal of each area.
export function useNotificationControls(): NotificationControls {
  const { settings, ready, loadFailed } = useNotificationSettings();
  const patch = usePatchNotificationSettings();
  const [problems, setProblems] = useState<Partial<Record<SettingsArea, unknown>>>({});
  const forget = useCallback((area: SettingsArea) => {
    setProblems((current) =>
      Object.fromEntries(Object.entries(current).filter(([key]) => key !== area)),
    );
  }, []);
  const save = useCallback(
    (area: SettingsArea, change: NotificationPatch) => {
      forget(area);
      patch(change, {
        onError: (error) => {
          setProblems((current) => ({ ...current, [area]: error }));
        },
      });
    },
    [patch, forget],
  );
  const problemOf = useCallback((area: SettingsArea) => problems[area], [problems]);
  return { settings, ready, loadFailed, save, problemOf, forget };
}
