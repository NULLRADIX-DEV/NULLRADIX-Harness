import type { NotificationEvent, NotificationPatch, SecretChannel } from './queries';

// A patch of the fields every channel has, put under the channel's name.
export function channelPatch(
  channel: SecretChannel,
  change: { enabled?: boolean; events?: NotificationEvent[] },
): NotificationPatch {
  switch (channel) {
    case 'ntfy':
      return { ntfy: change };
    case 'telegram':
      return { telegram: change };
    case 'discord':
      return { discord: change };
  }
}
