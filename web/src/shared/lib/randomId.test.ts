import { afterEach, describe, expect, it, vi } from 'vitest';
import { randomId } from './randomId';

describe('randomId', () => {
  afterEach(() => {
    vi.unstubAllGlobals();
  });

  it('gives 32 hex digits that do not repeat', () => {
    const ids = new Set(Array.from({ length: 1000 }, randomId));
    expect(ids.size).toBe(1000);
    for (const id of ids) expect(id).toMatch(/^[0-9a-f]{32}$/);
  });

  it('works where the page is not a secure context', () => {
    const real = crypto;
    vi.stubGlobal('crypto', {
      getRandomValues: (bytes: Uint8Array<ArrayBuffer>) => real.getRandomValues(bytes),
    });
    expect(randomId()).toMatch(/^[0-9a-f]{32}$/);
  });
});
