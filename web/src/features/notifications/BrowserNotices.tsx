import { useEffect, useEffectEvent } from 'react';
import { useNavigate } from 'react-router';
import { inDesktopShell } from '../../shared/lib/desktop';
import { isAppPath, onNotice, type NoticeEvent } from '../../shared/live/notices';

// Whether this tab should show a system notification now.
function showsNotices(): boolean {
  if (typeof Notification === 'undefined' || Notification.permission !== 'granted') return false;
  // the desktop shell has its own delivery
  if (inDesktopShell()) return false;
  return document.hidden || !document.hasFocus();
}

// Shows the notices the server sends while the delivery is "browser"; a click opens their page.
export function BrowserNotices() {
  const navigate = useNavigate();
  const open = useEffectEvent((path: string) => {
    void navigate(path);
  });

  useEffect(
    () =>
      onNotice((notice: NoticeEvent) => {
        if (!showsNotices()) return;
        try {
          const shown = new Notification(notice.title, { body: notice.body, tag: notice.tag });
          shown.onclick = () => {
            window.focus();
            if (isAppPath(notice.path)) open(notice.path);
            shown.close();
          };
        } catch {
          // a browser that refuses the constructor cannot show notices
        }
      }),
    [],
  );

  return null;
}
