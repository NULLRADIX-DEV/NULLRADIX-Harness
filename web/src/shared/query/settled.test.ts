import { describe, expect, it } from 'vitest';
import { settled } from './settled';

describe('settled', () => {
  it('gives the result of a call that works', async () => {
    await expect(settled(Promise.resolve(7))).resolves.toBe(7);
  });

  it('gives null for a call that failed', async () => {
    await expect(settled(Promise.reject(new Error('refused')))).resolves.toBeNull();
  });
});
