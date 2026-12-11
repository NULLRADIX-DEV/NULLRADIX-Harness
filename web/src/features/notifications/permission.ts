// Whether this browser has the Notification API at all.
export function canShowNotices(): boolean {
  return typeof Notification !== 'undefined';
}

export function noticePermission(): NotificationPermission {
  return canShowNotices() ? Notification.permission : 'denied';
}

// Asks the person; call it only from a click or key press, or the browser refuses to ask.
export async function requestNoticePermission(): Promise<NotificationPermission> {
  if (!canShowNotices()) return 'denied';
  try {
    return await Notification.requestPermission();
  } catch {
    return 'denied';
  }
}
