import { queryOptions, useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import type { QueryClient } from '@tanstack/react-query';
import { useCallback } from 'react';
import { api, type components } from '../../shared/api/client';
import { unwrap, unwrapEmpty } from '../../shared/api/errors';
import type { ChangeRegistry } from '../../shared/live/registry';

export type NotificationSettings = components['schemas']['NotificationSettingsDto'];
export type NotificationPatch = components['schemas']['UpdateNotificationSettings'];
export type NotificationEvent = components['schemas']['NotificationEventDto'];
export type NotificationChannel = components['schemas']['NotificationChannelDto'];
export type Delivery = components['schemas']['DeliveryDto'];
export type TelegramChat = components['schemas']['TelegramChatDto'];
// The channels that keep a secret in the vault.
export type SecretChannel = Extract<NotificationChannel, 'ntfy' | 'telegram' | 'discord'>;

export const DELIVERIES = ['off', 'desktop', 'browser'] as const satisfies readonly Delivery[];

// The ten events in the order the daemon stores them.
export const NOTIFICATION_EVENTS = [
  'session-waiting',
  'session-ready',
  'question',
  'research',
  'review',
  'blocked',
  'merge-waiting',
  'merged',
  'paused',
  'budget',
] as const satisfies readonly NotificationEvent[];

const PHONE_EVENTS: NotificationEvent[] = [
  'question',
  'research',
  'review',
  'blocked',
  'merge-waiting',
  'budget',
];

// What the daemon answers before anything was saved.
export const NOTIFICATION_DEFAULTS: NotificationSettings = {
  delivery: 'desktop',
  heroImage: false,
  events: [...NOTIFICATION_EVENTS],
  quietHours: { enabled: false, from: '22:00', to: '07:00' },
  ntfy: {
    enabled: false,
    server: 'https://ntfy.sh',
    topic: '',
    events: [...NOTIFICATION_EVENTS],
    hasToken: false,
    ready: false,
  },
  telegram: { enabled: false, chatId: '', events: PHONE_EVENTS, hasToken: false, ready: false },
  discord: { enabled: false, events: PHONE_EVENTS, hasWebhook: false, ready: false },
  saved: false,
};

export const notificationKeys = { all: ['notification-settings'] as const };

// Another tab or window saving a setting refreshes the answer.
export const notificationsLive: ChangeRegistry = {
  setting: [notificationKeys.all],
};

function named(value: unknown): boolean {
  return value !== undefined && value !== null;
}

// The fields a patch of a nested group names.
function namedFields(change: object | null | undefined): string[] {
  if (!change) return [];
  return Object.entries(change)
    .filter(([, value]) => named(value))
    .map(([field]) => field);
}

function withChange<T extends object>(current: T, change: object | null | undefined): T {
  const fields = namedFields(change);
  if (!change || fields.length === 0) return current;
  const set = Object.fromEntries(
    Object.entries(change).filter(([field]) => fields.includes(field)),
  );
  return { ...current, ...set };
}

// Puts the fields the patch names back to what they were.
function withoutChange<T extends object>(
  current: T,
  before: T,
  change: object | null | undefined,
): T {
  const fields = namedFields(change);
  if (fields.length === 0) return current;
  const old = before as Record<string, unknown>;
  return { ...current, ...Object.fromEntries(fields.map((field) => [field, old[field]])) };
}

// The settings after the patch: a group of fields changes only the fields it names.
export function applyPatch(
  settings: NotificationSettings,
  patch: NotificationPatch,
): NotificationSettings {
  return {
    ...settings,
    delivery: patch.delivery ?? settings.delivery,
    heroImage: patch.heroImage ?? settings.heroImage,
    events: patch.events ?? settings.events,
    quietHours: withChange(settings.quietHours, patch.quietHours),
    ntfy: withChange(settings.ntfy, patch.ntfy),
    telegram: withChange(settings.telegram, patch.telegram),
    discord: withChange(settings.discord, patch.discord),
  };
}

// Puts back what a failed patch changed, leaving the fields of later patches alone.
function revertPatch(
  current: NotificationSettings,
  before: NotificationSettings,
  patch: NotificationPatch,
): NotificationSettings {
  return {
    ...current,
    delivery: named(patch.delivery) ? before.delivery : current.delivery,
    heroImage: named(patch.heroImage) ? before.heroImage : current.heroImage,
    events: named(patch.events) ? before.events : current.events,
    quietHours: withoutChange(current.quietHours, before.quietHours, patch.quietHours),
    ntfy: withoutChange(current.ntfy, before.ntfy, patch.ntfy),
    telegram: withoutChange(current.telegram, before.telegram, patch.telegram),
    discord: withoutChange(current.discord, before.discord, patch.discord),
  };
}

const SAVE_KEY = ['notification-settings', 'save'] as const;

// Saves and secret writes of the settings run one at a time, in the order they were made.
const SAVE_SCOPE = { id: 'notification-settings' } as const;

// Counts failed saves of a client; a patch made before the latest failure is dropped.
const FAILED_KEY = ['notification-failed-saves'] as const;

function failedSaves(client: QueryClient): number {
  return client.getQueryData<number>(FAILED_KEY) ?? 0;
}

// A patch that was queued behind a save that failed is not sent: it was built on the failed one.
export class DroppedSaveError extends Error {
  constructor() {
    super('An earlier change was not saved, so this one was dropped.');
    this.name = 'DroppedSaveError';
  }
}

export function notificationSettingsQuery() {
  return queryOptions({
    queryKey: notificationKeys.all,
    queryFn: async ({ client }) => {
      const settings = unwrap(await api.GET('/api/v1/settings/notifications'));
      // an answer without a patch still on its way would undo it; the last patch asks again
      const shown = client.getQueryData<NotificationSettings>(notificationKeys.all);
      if (client.isMutating({ mutationKey: SAVE_KEY }) > 0 && shown) return shown;
      return settings;
    },
  });
}

// The settings with defaults filled in until the daemon has answered.
export function useNotificationSettings(): {
  settings: NotificationSettings;
  ready: boolean;
  loadFailed: boolean;
} {
  const query = useQuery(notificationSettingsQuery());
  return {
    settings: query.data ?? NOTIFICATION_DEFAULTS,
    ready: query.data !== undefined,
    loadFailed: query.isError && query.data === undefined,
  };
}

interface Saving {
  patch: NotificationPatch;
  // what was shown before the patch, to put back what the daemon refused
  before: NotificationSettings;
  // failed saves seen when the patch was made
  failures: number;
}

// Saves a patch at once; a refusal puts the fields back, drops queued patches and asks again.
export function usePatchNotificationSettings() {
  const queryClient = useQueryClient();
  const { mutateAsync } = useMutation({
    mutationKey: SAVE_KEY,
    // one patch at a time, in the order they were made
    scope: SAVE_SCOPE,
    mutationFn: async ({ patch, failures }: Saving) => {
      if (failures !== failedSaves(queryClient)) throw new DroppedSaveError();
      return unwrap(await api.PATCH('/api/v1/settings/notifications', { body: patch }));
    },
    onError: (error, { patch, before }) => {
      // a dropped patch changed nothing on the daemon; the new answer replaces the screen
      if (error instanceof DroppedSaveError) return;
      queryClient.setQueryData(FAILED_KEY, failedSaves(queryClient) + 1);
      queryClient.setQueryData<NotificationSettings>(notificationKeys.all, (current) =>
        revertPatch(current ?? before, before, patch),
      );
    },
    onSettled: () => {
      // this save still counts as running here
      if (queryClient.isMutating({ mutationKey: SAVE_KEY }) <= 1) {
        void queryClient.invalidateQueries({ queryKey: notificationKeys.all });
      }
    },
  });
  return useCallback(
    (patch: NotificationPatch, options?: { onError?: (error: unknown) => void }) => {
      void queryClient.cancelQueries({ queryKey: notificationKeys.all }, { revert: false });
      const before =
        queryClient.getQueryData<NotificationSettings>(notificationKeys.all) ??
        NOTIFICATION_DEFAULTS;
      queryClient.setQueryData(notificationKeys.all, applyPatch(before, patch));
      mutateAsync({ patch, before, failures: failedSaves(queryClient) }).catch((error: unknown) => {
        options?.onError?.(error);
      });
    },
    [queryClient, mutateAsync],
  );
}

// Sends a sample notice through the channel; it ignores events and quiet hours.
export function useTestNotification(channel: NotificationChannel) {
  return useMutation({
    mutationFn: async () => {
      unwrapEmpty(await api.POST('/api/v1/notifications/test', { body: { channel } }));
    },
  });
}

// Seals the secret of a channel; the daemon never gives it back.
export function useSetChannelSecret() {
  const queryClient = useQueryClient();
  return useMutation({
    // the variables hold the secret, so the cache keeps nothing once the call is over
    gcTime: 0,
    // after the queued settings saves, so a secret cannot overtake a target change
    scope: SAVE_SCOPE,
    mutationFn: async ({ channel, value }: { channel: SecretChannel; value: string }) => {
      unwrapEmpty(
        await api.PUT('/api/v1/settings/notifications/{channel}/secret', {
          params: { path: { channel } },
          body: { value },
        }),
      );
    },
    onSettled: () => queryClient.invalidateQueries({ queryKey: notificationKeys.all }),
  });
}

export function useClearChannelSecret() {
  const queryClient = useQueryClient();
  return useMutation({
    scope: SAVE_SCOPE,
    mutationFn: async (channel: SecretChannel) => {
      unwrapEmpty(
        await api.DELETE('/api/v1/settings/notifications/{channel}/secret', {
          params: { path: { channel } },
        }),
      );
    },
    onSettled: () => queryClient.invalidateQueries({ queryKey: notificationKeys.all }),
  });
}

// Asks the bot for the chats that wrote to it lately; nothing is kept.
export function useTelegramChats() {
  return useMutation({
    gcTime: 0,
    mutationFn: async (): Promise<TelegramChat[]> =>
      unwrap(await api.GET('/api/v1/notifications/telegram/chats')).items,
  });
}
