import { useId, type ReactNode } from 'react';
import { problemMessage } from '../../shared/api/problemMessage';
import { Alert } from '../../shared/ui/Alert';
import { Badge } from '../../shared/ui/Badge';
import { Button } from '../../shared/ui/Button';
import { FormError } from '../../shared/ui/FormError';
import { Panel } from '../../shared/ui/Panel';
import { Switch } from '../../shared/ui/Switch';
import { SettingRow } from '../settings/SettingRow';
import { channelPatch } from './channelPatch';
import type { NotificationControls } from './controls';
import { CHANNEL_NAME, CHANNEL_TEXT, NOTIFICATION_EVENT_LABEL } from './labels';
import './notifications.css';
import {
  NOTIFICATION_EVENTS,
  useTestNotification,
  type NotificationEvent,
  type SecretChannel,
} from './queries';
import { testFailure } from './testNotice';

const SAVE_FALLBACK = 'Could not save the setting.';

interface ChannelCardProps {
  channel: SecretChannel;
  controls: NotificationControls;
  enabled: boolean;
  ready: boolean;
  events: readonly NotificationEvent[];
  // a short line under the name
  info?: ReactNode;
  // the fields of the channel, as setting rows
  children: ReactNode;
}

// The shell of a channel: name, switch and state, its fields, its events and the test.
export function ChannelCard({
  channel,
  controls,
  enabled,
  ready,
  events,
  info,
  children,
}: ChannelCardProps) {
  const { ready: loaded, save, problemOf } = controls;
  const name = CHANNEL_NAME[channel];
  const headingId = useId();
  const switchId = useId();
  const switchLabelId = useId();
  const test = useTestNotification(channel);
  const failure = test.isError ? testFailure(test.error, 'channel') : null;
  const enabledProblem = problemOf(`${channel}.enabled`);
  const eventsProblem = problemOf(`${channel}.events`);

  function toggle(event: NotificationEvent, on: boolean) {
    // the daemon stores the events in this order, so the list is sent in it
    const next = NOTIFICATION_EVENTS.filter((known) =>
      known === event ? on : events.includes(known),
    );
    save(`${channel}.events`, channelPatch(channel, { events: next }));
  }

  return (
    <Panel
      as="section"
      className="panel page-section settings-card channel-card"
      aria-labelledby={headingId}
    >
      <header className="channel-head">
        <h4 id={headingId}>{name}</h4>
        <Badge tone={ready ? 'ok' : 'neutral'}>
          {ready ? CHANNEL_TEXT.ready : CHANNEL_TEXT.notSetUp}
        </Badge>
        <div className="channel-enable setting-control">
          <label id={switchLabelId} htmlFor={switchId}>
            {CHANNEL_TEXT.enabled}
          </label>
          <Switch
            id={switchId}
            aria-labelledby={`${switchLabelId} ${headingId}`}
            disabled={!loaded}
            checked={enabled}
            onChange={(on) => {
              save(`${channel}.enabled`, channelPatch(channel, { enabled: on }));
            }}
          />
        </div>
      </header>
      {enabledProblem !== undefined && (
        <FormError message={problemMessage(enabledProblem, {}, SAVE_FALLBACK)} />
      )}
      {info && <p className="channel-info">{info}</p>}
      {children}
      {eventsProblem !== undefined && (
        <FormError message={problemMessage(eventsProblem, {}, 'Could not save the events.')} />
      )}
      <fieldset className="event-list channel-events" disabled={!loaded}>
        <legend className="channel-legend">{`Events for ${name}`}</legend>
        {NOTIFICATION_EVENTS.map((event) => (
          <label key={event} className="check">
            <input
              type="checkbox"
              checked={events.includes(event)}
              onChange={(change) => {
                toggle(event, change.target.checked);
              }}
            />
            {NOTIFICATION_EVENT_LABEL[event]}
          </label>
        ))}
      </fieldset>
      <SettingRow
        label="Test message"
        hint="Sends a sample message. Events and quiet hours do not apply."
      >
        {(control) => (
          <Button
            {...(control['aria-describedby'] && {
              'aria-describedby': control['aria-describedby'],
            })}
            aria-label={`${CHANNEL_TEXT.sendTest} to ${name}`}
            disabled={!ready || test.isPending}
            onClick={() => {
              test.mutate();
            }}
          >
            {CHANNEL_TEXT.sendTest}
          </Button>
        )}
      </SettingRow>
      {test.isSuccess && <Alert tone="info" title={`Test message sent to ${name}.`} />}
      {failure && (
        <Alert tone="danger" title={failure.title}>
          {failure.detail}
        </Alert>
      )}
    </Panel>
  );
}
