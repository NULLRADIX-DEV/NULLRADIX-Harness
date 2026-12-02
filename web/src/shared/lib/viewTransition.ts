const SCOPE_ATTRIBUTE = 'vt';

interface TransitionDocument {
  startViewTransition?: (update: () => void) => { finished: Promise<unknown> };
}

function reducedMotion(): boolean {
  return (
    typeof window.matchMedia === 'function' &&
    window.matchMedia('(prefers-reduced-motion: reduce)').matches
  );
}

// Runs update inside a view transition when the browser has one, else right away.
export function withViewTransition(update: () => void, scope?: string): void {
  const doc = document as unknown as TransitionDocument;
  if (typeof doc.startViewTransition !== 'function' || reducedMotion()) {
    update();
    return;
  }
  const root = document.documentElement;
  if (scope) root.dataset[SCOPE_ATTRIBUTE] = scope;
  const clear = () => {
    if (scope) root.removeAttribute('data-' + SCOPE_ATTRIBUTE);
  };
  try {
    doc.startViewTransition(update).finished.then(clear, clear);
  } catch {
    clear();
    update();
  }
}
