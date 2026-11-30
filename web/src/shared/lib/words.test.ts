import { describe, expect, it } from 'vitest';
import { hasEveryWord, queryWords } from './words';

describe('queryWords', () => {
  it('lowercases and splits on any white space', () => {
    expect(queryWords('  New\tTicket  ARC-7 ')).toEqual(['new', 'ticket', 'arc-7']);
  });

  it('has no words for blank text', () => {
    expect(queryWords(' \n ')).toEqual([]);
  });
});

describe('hasEveryWord', () => {
  it('finds the words in any order', () => {
    expect(hasEveryWord('pause the dispatcher', ['dispatcher', 'pause'])).toBe(true);
  });

  it('misses when one word is absent', () => {
    expect(hasEveryWord('pause the dispatcher', ['pause', 'board'])).toBe(false);
  });

  it('matches anything with no words', () => {
    expect(hasEveryWord('', [])).toBe(true);
  });
});
