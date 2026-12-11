import { describe, expect, it } from 'vitest';
import { findLines } from './relocate';

describe('findLines', () => {
  const text = ['# T', '', 'one', 'two', '', 'three'].join('\n');

  it('finds the lines where they are', () => {
    expect(findLines(text, 'one\ntwo', 3)).toEqual({ startLine: 3, endLine: 4 });
  });

  it('finds the lines where they moved to', () => {
    expect(findLines(`new\nlines\n${text}`, 'one\ntwo', 3)).toEqual({ startLine: 5, endLine: 6 });
  });

  it('takes the place nearest to the old one when the lines are there twice', () => {
    const twice = ['x', 'a', 'x', 'x', 'a', 'x', 'x', 'a', 'x'].join('\n');
    expect(findLines(twice, 'a', 5)).toEqual({ startLine: 5, endLine: 5 });
    expect(findLines(twice, 'a', 9)).toEqual({ startLine: 8, endLine: 8 });
  });

  it('is null when the lines changed', () => {
    expect(findLines(text.replace('two', 'TWO'), 'one\ntwo', 3)).toBeNull();
  });

  it('finds a start that repeats inside the lines', () => {
    expect(findLines('a\na\na\nb\nc', 'a\na\nb', 1)).toEqual({ startLine: 2, endLine: 4 });
  });

  it('matches whole lines only', () => {
    expect(findLines('xone\ntwo', 'one\ntwo', 1)).toBeNull();
  });
});
