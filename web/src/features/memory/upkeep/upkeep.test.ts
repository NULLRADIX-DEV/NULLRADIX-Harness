import { describe, expect, it } from 'vitest';
import { REVIEW_DAYS, entryLink, plural, reviewIn } from './upkeep';

describe('upkeep helpers', () => {
  it('puts the review date a number of days ahead', () => {
    expect(reviewIn(REVIEW_DAYS, 1000)).toBe(1000 + 90 * 24 * 60 * 60 * 1000);
  });

  it('links an entry in its area', () => {
    expect(entryLink('abc', null)).toBe('/memory?entry=abc');
    expect(entryLink('abc', 'ARC')).toBe('/memory?project=ARC&entry=abc');
  });

  it('counts with the right noun', () => {
    expect(plural(1, 'group', 'groups')).toBe('1 group');
    expect(plural(3, 'group', 'groups')).toBe('3 groups');
  });
});
