import { afterEach, describe, expect, it, vi } from 'vitest';
import { withViewTransition } from './viewTransition';

interface Doc {
  startViewTransition?: unknown;
}

afterEach(() => {
  delete (document as Doc).startViewTransition;
  vi.unstubAllGlobals();
  delete document.documentElement.dataset['vt'];
});

describe('withViewTransition', () => {
  it('runs the update at once without the API', () => {
    const update = vi.fn();
    withViewTransition(update);
    expect(update).toHaveBeenCalledOnce();
  });

  it('wraps the update in a transition and scopes the root', async () => {
    let finish: () => void = () => undefined;
    const finished = new Promise<void>((resolve) => {
      finish = resolve;
    });
    const start = vi.fn((cb: () => void) => {
      cb();
      return { finished };
    });
    (document as Doc).startViewTransition = start;
    const update = vi.fn();
    withViewTransition(update, 'theme');
    expect(start).toHaveBeenCalledOnce();
    expect(update).toHaveBeenCalledOnce();
    expect(document.documentElement.dataset['vt']).toBe('theme');
    finish();
    await finished;
    await Promise.resolve();
    expect(document.documentElement.dataset['vt']).toBeUndefined();
  });

  it('skips the transition under reduced motion', () => {
    const start = vi.fn();
    (document as Doc).startViewTransition = start;
    vi.stubGlobal('matchMedia', () => ({ matches: true }));
    const update = vi.fn();
    withViewTransition(update, 'theme');
    expect(start).not.toHaveBeenCalled();
    expect(update).toHaveBeenCalledOnce();
    expect(document.documentElement.dataset['vt']).toBeUndefined();
  });

  it('still updates when starting the transition throws', () => {
    (document as Doc).startViewTransition = () => {
      throw new Error('busy');
    };
    const update = vi.fn();
    withViewTransition(update, 'theme');
    expect(update).toHaveBeenCalledOnce();
    expect(document.documentElement.dataset['vt']).toBeUndefined();
  });
});
