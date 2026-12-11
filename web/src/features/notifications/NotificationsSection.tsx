import { FormError } from '../../shared/ui/FormError';
import { useNotificationControls } from './controls';
import { DeliveryPanel } from './DeliveryPanel';
import { DiscordCard } from './DiscordCard';
import { EventsPanel } from './EventsPanel';
import { CHANNEL_TEXT } from './labels';
import { NtfyCard } from './NtfyCard';
import { QuietHoursPanel } from './QuietHoursPanel';
import { TelegramCard } from './TelegramCard';

export function NotificationsSection() {
  const controls = useNotificationControls();
  return (
    <>
      {controls.loadFailed && <FormError message="Could not load the notification settings." />}
      <DeliveryPanel controls={controls} />
      <EventsPanel controls={controls} />
      <QuietHoursPanel controls={controls} />
      <section className="channel-group" aria-labelledby="notifications-channels-heading">
        <h3 id="notifications-channels-heading">{CHANNEL_TEXT.group}</h3>
        <p className="muted">
          Send notices to your phone or a chat. Quiet hours apply. A message carries no link, as
          your phone cannot reach this computer.
        </p>
        <NtfyCard controls={controls} />
        <TelegramCard controls={controls} />
        <DiscordCard controls={controls} />
      </section>
    </>
  );
}
