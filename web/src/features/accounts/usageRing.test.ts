import { describe, expect, it } from 'vitest';
import { initials, reachedLimit, resetTime } from './usageRing';

describe('initials', () => {
  it('takes the first letters of two words or the first two of one', () => {
    expect(initials('Private Max')).toBe('PM');
    expect(initials('support')).toBe('SU');
    expect(initials('ada@example.com')).toBe('AD');
    expect(initials('')).toBe('');
  });
});

describe('reachedLimit', () => {
  it('is true from the limit on and never without one', () => {
    expect(reachedLimit(49, 50)).toBe(false);
    expect(reachedLimit(50, 50)).toBe(true);
    expect(reachedLimit(100, null)).toBe(false);
    expect(reachedLimit(100, undefined)).toBe(false);
  });
});

describe('resetTime', () => {
  it('is empty without a reset and a time of day with one', () => {
    expect(resetTime(null)).toBeNull();
    expect(resetTime(undefined)).toBeNull();
    expect(resetTime(Date.UTC(2026, 0, 1, 12, 0))).toMatch(/\d/);
  });
});
