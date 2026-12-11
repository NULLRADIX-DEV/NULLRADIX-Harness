import { useId, useState } from 'react';
import { problemMessage } from '../../shared/api/problemMessage';
import { inDesktopShell } from '../../shared/lib/desktop';
import { Alert } from '../../shared/ui/Alert';
import { Button } from '../../shared/ui/Button';
import { Panel } from '../../shared/ui/Panel';
import { Switch } from '../../shared/ui/Switch';
import { SettingRow } from '../settings/SettingRow';
import type { NotificationControls } from './controls';
import { NOTIFICATION_TEXT } from './labels';
import './notifications.css';
import { canShowNotices, noticePermission, requestNoticePermission } from './permission';
import { DELIVERIES, useTestNotification, type Delivery } from './queries';
import { testFailure } from './testNotice';

const CARDS: Readonly<
  Record<Delivery, { label: string; hint: string; unsupported?: string; icon: string }>
> = {
  off: {
    label: NOTIFICATION_TEXT.off,
    hint: 'No notices.',
    icon: 'M5 5l14 14M9.5 4.6A6 6 0 0 1 18 10v3l1.5 3H8M6 10v3l-1.5 3H15M10 19a2 2 0 0 0 4 0',
  },
  desktop: {
    label: NOTIFICATION_TEXT.desktop,
    hint: 'A system notice, also while the window is hidden.',
    icon: 'M3 5h18v11H3zM8 20h8M12 16v4',
  },
  browser: {
    label: NOTIFICATION_TEXT.browser,
    hint: 'A browser notice while a NULLRADIX tab is open.',
    unsupported: 'This browser cannot show notices.',
    icon: 'M3 5h18v14H3zM3 9h18M6 7h.01M9 7h.01',
  },
};

const SAVE_FALLBACK = 'Could not save the setting.';

const TEST_HINT = 'Sends a sample notice. Events and quiet hours do not apply.';
const TEST_HINT_BROWSER = `${TEST_HINT} A tab that is in front shows none, so switch to another window.`;

export function DeliveryPanel({ controls }: { controls: NotificationControls }) {
  const { settings, ready, save, problemOf, forget } = controls;
  const delivery = settings.delivery;
  const shell = inDesktopShell();
  const group = useId();
  const [asking, setAsking] = useState(false);
  const [refused, setRefused] = useState(false);
  const test = useTestNotification(delivery === 'browser' ? 'browser' : 'desktop');

  async function choose(next: Delivery) {
    setRefused(false);
    forget('delivery');
    test.reset();
    // the question must come from this click, so nothing is awaited before it
    if (next === 'browser' && noticePermission() !== 'granted') {
      setAsking(true);
      const answer = await requestNoticePermission();
      setAsking(false);
      if (answer !== 'granted') {
        setRefused(true);
        return;
      }
    }
    save('delivery', { delivery: next });
  }

  async function allow() {
    setAsking(true);
    await requestNoticePermission();
    setAsking(false);
  }

  const permission = noticePermission();
  const failure = test.isError ? testFailure(test.error) : null;
  const deliveryProblem = problemOf('delivery');
  const heroProblem = problemOf('heroImage');
  return (
    <Panel
      as="section"
      className="panel page-section settings-card"
      aria-labelledby="notifications-delivery-heading"
    >
      <h3 id="notifications-delivery-heading">{NOTIFICATION_TEXT.delivery}</h3>
      {shell ? (
        <SettingRow
          label={NOTIFICATION_TEXT.show}
          hint={
            delivery === 'browser'
              ? 'Notices show in browser tabs, not in this app. Turn off to stop them.'
              : 'A system notice, also while the window is hidden.'
          }
        >
          {(control) => (
            <Switch
              {...control}
              disabled={!ready || asking}
              checked={delivery !== 'off'}
              onChange={(on) => {
                void choose(on ? 'desktop' : 'off');
              }}
            />
          )}
        </SettingRow>
      ) : (
        <div
          className="delivery-grid"
          role="radiogroup"
          aria-labelledby="notifications-delivery-heading"
        >
          {DELIVERIES.map((value) => {
            const card = CARDS[value];
            const blocked = value === 'browser' && !canShowNotices();
            const nameId = `${group}-${value}-name`;
            const hintId = `${group}-${value}-hint`;
            return (
              <label
                key={value}
                className={`delivery-card${delivery === value ? ' active' : ''}${blocked ? ' unavailable' : ''}`}
              >
                <input
                  type="radio"
                  name={group}
                  className="delivery-select"
                  checked={delivery === value}
                  disabled={!ready || asking || blocked}
                  aria-labelledby={nameId}
                  aria-describedby={hintId}
                  onChange={() => {
                    void choose(value);
                  }}
                />
                <svg className="delivery-icon" viewBox="0 0 24 24" aria-hidden="true">
                  <path d={card.icon} />
                </svg>
                <strong id={nameId}>{card.label}</strong>
                <span className="delivery-hint" id={hintId}>
                  {blocked ? card.unsupported : card.hint}
                </span>
              </label>
            );
          })}
        </div>
      )}
      {refused && (
        <Alert tone="danger" title="Browser notices were not allowed">
          The browser did not give permission, so nothing was saved. Allow notices for this site in
          the browser settings, then choose Browser again.
        </Alert>
      )}
      {deliveryProblem !== undefined && (
        <Alert tone="danger" title="Could not change the delivery">
          {problemMessage(deliveryProblem, {}, SAVE_FALLBACK)}
        </Alert>
      )}
      {delivery === 'browser' && !shell && canShowNotices() && permission === 'default' && (
        <Alert tone="warning" title="This browser has not allowed notices yet">
          <p>No notice shows here until you allow them.</p>
          <Button
            disabled={asking}
            onClick={() => {
              void allow();
            }}
          >
            {NOTIFICATION_TEXT.allowNotices}
          </Button>
        </Alert>
      )}
      {delivery === 'browser' && !shell && canShowNotices() && permission === 'denied' && (
        <Alert tone="warning" title="This browser blocks notices">
          Allow notices for this site in the browser settings.
        </Alert>
      )}
      {delivery === 'desktop' && (
        <SettingRow
          label={NOTIFICATION_TEXT.heroImage}
          hint="Windows only"
          error={heroProblem === undefined ? null : problemMessage(heroProblem, {}, SAVE_FALLBACK)}
        >
          {(control) => (
            <Switch
              {...control}
              disabled={!ready}
              checked={settings.heroImage}
              onChange={(heroImage) => {
                save('heroImage', { heroImage });
              }}
            />
          )}
        </SettingRow>
      )}
      <SettingRow
        label={NOTIFICATION_TEXT.test}
        hint={delivery === 'browser' ? TEST_HINT_BROWSER : TEST_HINT}
      >
        {(control) => (
          <Button
            {...(control['aria-describedby'] && {
              'aria-describedby': control['aria-describedby'],
            })}
            disabled={!ready || delivery === 'off' || test.isPending}
            onClick={() => {
              test.mutate();
            }}
          >
            {NOTIFICATION_TEXT.sendTest}
          </Button>
        )}
      </SettingRow>
      {test.isSuccess && <Alert tone="info" title="Test notice sent." />}
      {failure && (
        <Alert tone="danger" title={failure.title}>
          {failure.detail}
        </Alert>
      )}
    </Panel>
  );
}
