// Tells views that the shell is about to change their width and when it is done.
export type ShellResizePhase = 'start' | 'end';

const EVENT = 'nullradix:shell-resize';
// A little longer than the sidebar transition, in case no transitionend arrives
const SETTLE_MS = 320;

let timer: number | undefined;

export function announceShellResize(): void {
  window.clearTimeout(timer);
  window.dispatchEvent(new CustomEvent<ShellResizePhase>(EVENT, { detail: 'start' }));
  timer = window.setTimeout(() => {
    window.dispatchEvent(new CustomEvent<ShellResizePhase>(EVENT, { detail: 'end' }));
  }, SETTLE_MS);
}

export function onShellResize(listener: (phase: ShellResizePhase) => void): () => void {
  const handle = (event: Event) => {
    listener((event as CustomEvent<ShellResizePhase>).detail);
  };
  window.addEventListener(EVENT, handle);
  return () => {
    window.removeEventListener(EVENT, handle);
  };
}
