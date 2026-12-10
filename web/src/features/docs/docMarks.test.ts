import { describe, expect, it } from 'vitest';
import { findTerm, markFirst } from './docMarks';

describe('findTerm', () => {
  it('finds every place, case ignored, without overlap', () => {
    expect(findTerm('Sign in, sign IN, SIGN in', 'sign in')).toEqual([
      [0, 7],
      [9, 16],
      [18, 25],
    ]);
    expect(findTerm('aaaa', 'aa')).toEqual([
      [0, 2],
      [2, 4],
    ]);
  });

  it('finds nothing for an empty term or a missing one', () => {
    expect(findTerm('text', '')).toEqual([]);
    expect(findTerm('text', 'xyz')).toEqual([]);
  });

  it('matches letters that are not ASCII', () => {
    const [upperA, lowerA] = [String.fromCodePoint(0xc4), String.fromCodePoint(0xe4)];
    expect(findTerm('Der ' + upperA + 'rger w' + lowerA + 'chst', lowerA + 'rger')).toEqual([
      [4, 9],
    ]);
    expect(findTerm('der ' + lowerA + 'rger', upperA + 'RGER')).toEqual([[4, 9]]);
  });

  it('keeps the indexes of the text when a capital turns into two units in lower case', () => {
    // U+0130 is one unit and becomes the two units i and U+0307 in lower case
    const text = String.fromCodePoint(0x130) + 'x tail';
    expect(findTerm(text, 'tail')).toEqual([[3, 7]]);
    expect(text.slice(3, 7)).toBe('tail');
    expect(findTerm(text, 'x')).toEqual([[1, 2]]);
  });

  it('takes a character outside the basic plane as one place', () => {
    const wide = String.fromCodePoint(0x1d400);
    const text = 'a ' + wide + 'b c';
    const [span] = findTerm(text, wide + 'b');
    expect(span).toEqual([2, 5]);
    expect(text.slice(...(span ?? [0, 0]))).toBe(wide + 'b');
  });
});

describe('markFirst', () => {
  it('cuts the text around the first hit', () => {
    expect(markFirst('the Login page, the login form', 'login')).toEqual({
      before: 'the ',
      hit: 'Login',
      after: ' page, the login form',
    });
  });

  it('gives null when the term is not in the text', () => {
    expect(markFirst('nothing here', 'login')).toBeNull();
  });
});
