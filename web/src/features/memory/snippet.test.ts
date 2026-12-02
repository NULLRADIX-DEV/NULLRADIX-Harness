import { describe, expect, it } from 'vitest';
import { snippetParts } from './snippet';

describe('snippetParts', () => {
  it('splits at the hit marks', () => {
    expect(snippetParts('a \u0002b\u0003 c')).toEqual([
      { text: 'a ', hit: false },
      { text: 'b', hit: true },
      { text: ' c', hit: false },
    ]);
  });

  it('keeps text without marks whole and tolerates an open mark', () => {
    expect(snippetParts('plain')).toEqual([{ text: 'plain', hit: false }]);
    expect(snippetParts('x \u0002open')).toEqual([
      { text: 'x ', hit: false },
      { text: 'open', hit: true },
    ]);
    expect(snippetParts('')).toEqual([]);
  });
});
