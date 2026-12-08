import { describe, expect, it } from 'vitest';
import { runLimited } from './runLimited';

describe('runLimited', () => {
  it('runs at most the limit at a time and keeps the order of the items', async () => {
    let running = 0;
    let most = 0;
    const results = await runLimited([1, 2, 3, 4, 5, 6, 7], 3, async (item) => {
      running += 1;
      most = Math.max(most, running);
      await Promise.resolve();
      await Promise.resolve();
      running -= 1;
      return item * 2;
    });
    expect(results).toEqual([2, 4, 6, 8, 10, 12, 14]);
    expect(most).toBe(3);
  });

  it('returns nothing for no items', async () => {
    expect(await runLimited([], 4, () => Promise.resolve(1))).toEqual([]);
  });
});
