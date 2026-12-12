import { describe, expect, it } from 'vitest';
import { changeLabel } from './labels';

describe('changeLabel', () => {
  it('tells a restore from the archive apart from a restore of an older version', () => {
    expect(changeLabel('restore')).toBe('Brought back from archive');
    expect(changeLabel('rollback')).toBe('Restored an older version');
  });
});
