import { useCallback, useState } from 'react';
import { fieldErrors } from '../../shared/api/fieldErrors';
import { problemMessage, type ProblemMessages } from '../../shared/api/problemMessage';
import {
  DroppedSaveError,
  useNotificationSettings,
  usePatchNotificationSettings,
  type NotificationPatch,
  type NotificationSettings,
} from './queries';

// The groups of settings that show a refusal of their own.
export type SettingsArea = 'delivery' | 'heroImage' | 'events' | 'quietHours' | ChannelArea;

// The settings of a channel card that show a refusal where they sit.
export type ChannelArea =
  | `${'ntfy' | 'telegram' | 'discord'}.${'enabled' | 'events'}`
  | 'ntfy.server'
  | 'ntfy.topic'
  | 'telegram.chatId';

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

export const DROPPED_SAVE_TEXT = 'An earlier change failed, so this one was not sent.';

// What a failed save says: a dropped one names the earlier failure, the others the daemon's text.
export function saveMessage(
  error: unknown,
  messages: ProblemMessages,
  fallback: string,
): string | null {
  if (error instanceof DroppedSaveError) return DROPPED_SAVE_TEXT;
  return problemMessage(error, messages, fallback);
}

// What a refused save of one field says: the daemon's text for the field, else for the whole save.
export function fieldProblem(problem: unknown, field: string): string | undefined {
  if (problem === undefined) return undefined;
  return (
    fieldErrors(problem)[field] ??
    saveMessage(problem, {}, 'Could not save the setting.') ??
    undefined
  );
}
