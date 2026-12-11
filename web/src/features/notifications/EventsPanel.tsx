import { problemMessage } from '../../shared/api/problemMessage';
import { FormError } from '../../shared/ui/FormError';
import { Panel } from '../../shared/ui/Panel';
import type { NotificationControls } from './controls';
import { NOTIFICATION_EVENT_LABEL, NOTIFICATION_TEXT } from './labels';
import { NOTIFICATION_EVENTS, type NotificationEvent } from './queries';

export function EventsPanel({ controls }: { controls: NotificationControls }) {
  const { settings, ready, save, problemOf } = controls;
  const problem = problemOf('events');
  // the daemon stores the events in this order, so the list is sent in it
  function toggle(event: NotificationEvent, on: boolean) {
    save('events', {
      events: NOTIFICATION_EVENTS.filter((known) =>
        known === event ? on : settings.events.includes(known),
      ),
    });
  }
  return (
    <Panel
      as="section"
      className="panel page-section settings-card"
      aria-labelledby="notifications-events-heading"
    >
      <h3 id="notifications-events-heading">{NOTIFICATION_TEXT.events}</h3>
      <p className="muted">
        {settings.delivery === 'off'
          ? 'Delivery is off, so no notice shows. Choose Desktop or Browser to pick events.'
          : 'The notices that Desktop or Browser delivery shows.'}
      </p>
      {problem !== undefined && (
        <FormError message={problemMessage(problem, {}, 'Could not save the events.')} />
      )}
      <fieldset className="event-list" disabled={!ready || settings.delivery === 'off'}>
        <legend className="visually-hidden">{NOTIFICATION_TEXT.eventsLegend}</legend>
        {NOTIFICATION_EVENTS.map((event) => (
          <label key={event} className="check">
            <input
              type="checkbox"
              checked={settings.events.includes(event)}
              onChange={(change) => {
                toggle(event, change.target.checked);
              }}
            />
            {NOTIFICATION_EVENT_LABEL[event]}
          </label>
        ))}
      </fieldset>
    </Panel>
  );
}
