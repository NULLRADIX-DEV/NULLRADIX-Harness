import type { NotificationEvent } from './queries';

export const NOTIFICATIONS_LABEL = 'Notifications';

// What desktop and browser notices can tell, in the order of the settings.
export const NOTIFICATION_EVENT_LABEL: Readonly<Record<NotificationEvent, string>> = {
  'session-waiting': 'Session needs an answer',
  'session-ready': 'Session is done',
  question: 'New question',
  research: 'Research is in',
  review: 'Ready for review',
  blocked: 'Blocked or stuck',
  'merge-waiting': 'Merge waiting',
  merged: 'Merged',
  paused: 'Dispatcher paused',
  budget: 'Budget',
};

// Texts of the notification settings: shown there and found by the filter.
export const NOTIFICATION_TEXT = {
  delivery: 'Delivery',
  off: 'Off',
  desktop: 'Desktop',
  browser: 'Browser',
  show: 'Show notifications',
  heroImage: 'Large image when a session waits',
  events: 'Events',
  eventsLegend: 'Show a notice for',
  quietHours: 'Quiet hours',
  quietStart: 'Starts at',
  quietEnd: 'Ends at',
  test: 'Test notice',
  sendTest: 'Send a test',
  allowNotices: 'Allow notices',
} as const;
