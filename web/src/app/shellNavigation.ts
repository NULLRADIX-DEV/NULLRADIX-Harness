import { appPathOf } from './host/appPath';

// Sent by the desktop shell with the page to open as its detail.
export const OPEN_EVENT = 'nullradix:open';

interface Navigator {
  navigate: (to: string) => Promise<void>;
}

// Opens the pages the desktop shell asks for through the router; its guards are asked.
export function followShell(router: Navigator): () => void {
  function onOpen(event: Event) {
    const path = event instanceof CustomEvent ? appPathOf(event.detail) : null;
    if (path !== null) void router.navigate(path);
  }
  window.addEventListener(OPEN_EVENT, onOpen);
  return () => {
    window.removeEventListener(OPEN_EVENT, onOpen);
  };
}
