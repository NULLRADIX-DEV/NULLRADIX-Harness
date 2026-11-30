import Elk from 'elkjs/lib/elk.bundled.js';
import { expect, it } from 'vitest';
import ElkUnavailable from './elkStub';

it('builds without the ELK layout', async () => {
  expect(Elk).toBe(ElkUnavailable);
  await expect(new ElkUnavailable().layout()).rejects.toThrow('ELK layout is not available');
});
