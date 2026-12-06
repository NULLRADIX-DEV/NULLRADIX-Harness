import { localListSetting } from '../../shared/lib/localListSetting';
import { localSetting } from '../../shared/lib/localSetting';
import { TIMELINE_KINDS } from './timeline';

export const TIMELINE_ORDERS = ['newest', 'oldest'] as const;
export type TimelineOrder = (typeof TIMELINE_ORDERS)[number];

// Kept per viewer in this browser until user settings live on the server.
export const orderSetting = localSetting<TimelineOrder>(
  'nullradix-timeline-order',
  TIMELINE_ORDERS,
  'newest',
);

export const hiddenKindsSetting = localListSetting('nullradix-timeline-hidden', TIMELINE_KINDS);
