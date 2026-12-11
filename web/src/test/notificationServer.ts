import {
  NOTIFICATION_DEFAULTS,
  type NotificationPatch,
  type NotificationSettings,
} from '../features/notifications/queries';
import { json, type Handler } from './fakeApi';

// The notification settings as the daemon keeps them: a patch changes the fields it names.
export function notificationServer(seed: Partial<NotificationSettings> = {}) {
  let state: NotificationSettings = { ...NOTIFICATION_DEFAULTS, ...seed };
  const patches: NotificationPatch[] = [];
  const tests: { channel: string }[] = [];
  const routes: Record<string, Handler> = {
    'GET /api/v1/settings/notifications': () => json(200, state),
    'PATCH /api/v1/settings/notifications': async (request) => {
      const body = (await request.json()) as NotificationPatch;
      patches.push(body);
      state = {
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
        saved: true,
      };
      return json(200, state);
    },
    'POST /api/v1/notifications/test': async (request) => {
      tests.push((await request.json()) as { channel: string });
      return new Response(null, { status: 204 });
    },
  };
  return { routes, patches, tests, state: () => state };
}
