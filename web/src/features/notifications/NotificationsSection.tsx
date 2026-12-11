import { FormError } from '../../shared/ui/FormError';
import { useNotificationControls } from './controls';
import { DeliveryPanel } from './DeliveryPanel';
import { EventsPanel } from './EventsPanel';
import { QuietHoursPanel } from './QuietHoursPanel';

export function NotificationsSection() {
  const controls = useNotificationControls();
  return (
    <>
      {controls.loadFailed && <FormError message="Could not load the notification settings." />}
      <DeliveryPanel controls={controls} />
      <EventsPanel controls={controls} />
      <QuietHoursPanel controls={controls} />
    </>
  );
}
