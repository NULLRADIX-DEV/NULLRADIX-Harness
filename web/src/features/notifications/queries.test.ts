import { describe, expect, it } from 'vitest';
import { liveRegistry } from '../../app/liveRegistry';
import { applyPatch, NOTIFICATION_DEFAULTS, notificationKeys } from './queries';

describe('applyPatch', () => {
  it('changes only the fields a group names', () => {
    const next = applyPatch(NOTIFICATION_DEFAULTS, { quietHours: { to: '06:00' } });
    expect(next.quietHours).toEqual({ enabled: false, from: '22:00', to: '06:00' });
    expect(next.delivery).toBe('desktop');
  });

  it('keeps the other fields of a channel', () => {
    const next = applyPatch(NOTIFICATION_DEFAULTS, { ntfy: { topic: 'my-topic' } });
    expect(next.ntfy).toEqual({ ...NOTIFICATION_DEFAULTS.ntfy, topic: 'my-topic' });
    expect(next.telegram).toBe(NOTIFICATION_DEFAULTS.telegram);
  });

  it('replaces the whole list of events', () => {
    expect(applyPatch(NOTIFICATION_DEFAULTS, { events: ['merged'] }).events).toEqual(['merged']);
  });

  it('ignores fields that are null', () => {
    const next = applyPatch(NOTIFICATION_DEFAULTS, { delivery: null, quietHours: { from: null } });
    expect(next).toEqual(NOTIFICATION_DEFAULTS);
  });
});

describe('the live registry', () => {
  it('refreshes the notification settings when a setting changes', () => {
    expect(liveRegistry['setting']).toContainEqual(notificationKeys.all);
  });
});
