import { ChannelCard } from './ChannelCard';
import type { NotificationControls } from './controls';
import { CHANNEL_TEXT } from './labels';
import { SecretField } from './SecretField';

export function DiscordCard({ controls }: { controls: NotificationControls }) {
  const discord = controls.settings.discord;
  return (
    <ChannelCard
      channel="discord"
      controls={controls}
      enabled={discord.enabled}
      ready={discord.ready}
      events={discord.events}
    >
      <SecretField
        channel="discord"
        label={CHANNEL_TEXT.webhook}
        noun="webhook URL"
        hint="In Discord, open the channel settings, then Integrations, then Webhooks, and copy the URL."
        placeholder="https://discord.com/api/webhooks/..."
        stored={discord.hasWebhook}
        disabled={!controls.ready}
      />
    </ChannelCard>
  );
}
