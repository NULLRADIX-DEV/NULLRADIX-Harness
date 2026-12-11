import { describe, expect, it } from 'vitest';
import { findLines } from './relocate';

describe('findLines', () => {
  const text = ['# T', '', 'one', 'two', '', 'three'].join('\n');

  it('finds the lines where they are', () => {
    expect(findLines(text, 'one\ntwo')).toEqual([{ startLine: 3, endLine: 4 }]);
  });

  it('finds the lines where they moved to', () => {
    expect(findLines(`new\nlines\n${text}`, 'one\ntwo')).toEqual([{ startLine: 5, endLine: 6 }]);
  });

  it('reports the first two places when the lines are there more than once', () => {
    const twice = ['x', 'a', 'x', 'x', 'a', 'x', 'x', 'a', 'x'].join('\n');
    expect(findLines(twice, 'a')).toEqual([
      { startLine: 2, endLine: 2 },
      { startLine: 5, endLine: 5 },
    ]);
  });

  it('reports a single blank line as many places in a text with several', () => {
    expect(findLines('a\n\nb\n\nc', '').length).toBe(2);
  });

  it('reports a one-line item that is repeated', () => {
    expect(findLines('- TBD\n\n## Next\n\n- TBD\n', '- TBD').length).toBe(2);
  });

  it('is empty when the lines changed', () => {
    expect(findLines(text.replace('two', 'TWO'), 'one\ntwo')).toEqual([]);
  });

  it('finds a start that repeats inside the lines', () => {
    expect(findLines('a\na\na\nb\nc', 'a\na\nb')).toEqual([{ startLine: 2, endLine: 4 }]);
  });

  it('matches whole lines only', () => {
    expect(findLines('xone\ntwo', 'one\ntwo')).toEqual([]);
  });
});
