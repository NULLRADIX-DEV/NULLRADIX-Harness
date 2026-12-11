import {
  NOTIFICATION_DEFAULTS,
  type NotificationPatch,
  type NotificationSettings,
  type SecretChannel,
  type TelegramChat,
} from '../features/notifications/queries';
import { json, type Handler } from './fakeApi';

const SECRET_CHANNELS: readonly SecretChannel[] = ['ntfy', 'telegram', 'discord'];

// The fields a patch of a group names; null and left out fields change nothing.
function named(change: object | null | undefined): object {
  return Object.fromEntries(
    Object.entries(change ?? {}).filter(([, value]) => value !== undefined && value !== null),
  );
}

// What the daemon derives from the stored fields and secrets.
function withReady(state: NotificationSettings): NotificationSettings {
  const { ntfy, telegram, discord } = state;
  return {
    ...state,
    ntfy: { ...ntfy, ready: ntfy.enabled && ntfy.topic !== '' },
    telegram: {
      ...telegram,
      ready: telegram.enabled && telegram.chatId !== '' && telegram.hasToken,
    },
    discord: { ...discord, ready: discord.enabled && discord.hasWebhook },
  };
}

// The notification settings as the daemon keeps them; secrets never come back.
export function notificationServer(
  seed: Partial<NotificationSettings> = {},
  options: { chats?: TelegramChat[]; refuseSecret?: () => Response | null } = {},
) {
  let state: NotificationSettings = withReady({ ...NOTIFICATION_DEFAULTS, ...seed });
  const patches: NotificationPatch[] = [];
  const tests: { channel: string }[] = [];
  const secretWrites: { channel: SecretChannel; value: string }[] = [];
  const secretClears: SecretChannel[] = [];
  let chatRequests = 0;

  function setSecret(channel: SecretChannel, stored: boolean) {
    if (channel === 'discord')
      state = withReady({ ...state, discord: { ...state.discord, hasWebhook: stored } });
    else state = withReady({ ...state, [channel]: { ...state[channel], hasToken: stored } });
  }

  const routes: Record<string, Handler> = {
    'GET /api/v1/settings/notifications': () => json(200, state),
    'PATCH /api/v1/settings/notifications': async (request) => {
      const body = (await request.json()) as NotificationPatch;
      patches.push(body);
      const server = body.ntfy?.server;
      // a token never goes to a server it was not entered for
      const serverChanged = server !== undefined && server !== null && server !== state.ntfy.server;
      state = withReady({
        ...state,
        ...(body.delivery && { delivery: body.delivery }),
        ...(body.heroImage !== undefined &&
          body.heroImage !== null && { heroImage: body.heroImage }),
        ...(body.events && { events: body.events }),
        quietHours: {
          enabled: body.quietHours?.enabled ?? state.quietHours.enabled,
          from: body.quietHours?.from ?? state.quietHours.from,
          to: body.quietHours?.to ?? state.quietHours.to,
        },
        ntfy: {
          ...state.ntfy,
          ...named(body.ntfy),
          ...(serverChanged && { hasToken: false }),
        },
        telegram: { ...state.telegram, ...named(body.telegram) },
        discord: { ...state.discord, ...named(body.discord) },
        saved: true,
      });
      return json(200, state);
    },
    'POST /api/v1/notifications/test': async (request) => {
      tests.push((await request.json()) as { channel: string });
      return new Response(null, { status: 204 });
    },
    'GET /api/v1/notifications/telegram/chats': () => {
      chatRequests += 1;
      return json(200, { items: options.chats ?? [] });
    },
  };
  for (const channel of SECRET_CHANNELS) {
    const path = `/api/v1/settings/notifications/${channel}/secret`;
    routes[`PUT ${path}`] = async (request) => {
      const refusal = options.refuseSecret?.();
      if (refusal) return refusal;
      const body = (await request.json()) as { value: string };
      secretWrites.push({ channel, value: body.value });
      setSecret(channel, true);
      return new Response(null, { status: 204 });
    };
    routes[`DELETE ${path}`] = () => {
      const refusal = options.refuseSecret?.();
      if (refusal) return refusal;
      secretClears.push(channel);
      setSecret(channel, false);
      return new Response(null, { status: 204 });
    };
  }
  return {
    routes,
    patches,
    tests,
    secretWrites,
    secretClears,
    chatRequests: () => chatRequests,
    state: () => state,
  };
}
