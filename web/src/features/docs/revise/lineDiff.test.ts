import { describe, expect, it } from 'vitest';
import { fold, hasChange, lineDiff } from './lineDiff';

const kinds = (original: string, proposal: string) =>
  lineDiff(original, proposal).map((row) => `${row.kind}:${row.text}`);

describe('lineDiff', () => {
  it('shows equal texts as unchanged lines only', () => {
    const rows = lineDiff('a\nb\nc', 'a\nb\nc');
    expect(rows.map((row) => row.kind)).toEqual(['same', 'same', 'same']);
    expect(hasChange(rows)).toBe(false);
  });

  it('keeps the lines around a change and shows the removed lines before the added ones', () => {
    expect(kinds('a\nb\nc\nd', 'a\nX\nY\nd')).toEqual([
      'same:a',
      'removed:b',
      'removed:c',
      'added:X',
      'added:Y',
      'same:d',
    ]);
  });

  it('shows lines added at the start or at the end', () => {
    expect(kinds('b\nc', 'a\nb\nc')).toEqual(['added:a', 'same:b', 'same:c']);
    expect(kinds('a\nb', 'a\nb\nc')).toEqual(['same:a', 'same:b', 'added:c']);
  });

  it('shows lines removed from the start or from the end', () => {
    expect(kinds('a\nb\nc', 'b\nc')).toEqual(['removed:a', 'same:b', 'same:c']);
    expect(kinds('a\nb\nc', 'a\nb')).toEqual(['same:a', 'same:b', 'removed:c']);
  });

  it('shows changes at both ends as one block, with no search for a match in between', () => {
    expect(kinds('a\nm\nz', 'b\nm\ny')).toEqual([
      'removed:a',
      'removed:m',
      'removed:z',
      'added:b',
      'added:m',
      'added:y',
    ]);
  });

  it('counts a line once when the end matches what the start already matched', () => {
    expect(kinds('a\nb', 'a\nb\nb')).toEqual(['same:a', 'same:b', 'added:b']);
    expect(kinds('a\nb\nb', 'a\nb')).toEqual(['same:a', 'same:b', 'removed:b']);
  });

  it('shows everything as removed and added when nothing is shared', () => {
    expect(kinds('a', 'b')).toEqual(['removed:a', 'added:b']);
  });

  it('shows a cleared proposal as the original lines removed', () => {
    expect(kinds('a\nb', '')).toEqual(['removed:a', 'removed:b', 'added:']);
  });
});

describe('fold', () => {
  const rows = lineDiff(
    ['1', '2', '3', '4', '5', '6', 'old', '7', '8', '9', '10', '11'].join('\n'),
    ['1', '2', '3', '4', '5', '6', 'new', '7', '8', '9', '10', '11'].join('\n'),
  );

  it('keeps a few unchanged lines at each end of the change and folds the rest', () => {
    const items = fold(rows, 2);
    expect(items[0]).toEqual({ kind: 'folded', count: 4 });
    expect(items.at(-1)).toEqual({ kind: 'folded', count: 3 });
    expect(items).toHaveLength(2 + 2 + 2 + 1 + 1);
  });

  it('folds nothing that would only hide one line', () => {
    const near = lineDiff('1\n2\n3\nold\n4\n5\n6', '1\n2\n3\nnew\n4\n5\n6');
    expect(fold(near, 2).some((row) => row.kind === 'folded')).toBe(false);
  });

  it('keeps the unchanged lines of a text that did not change', () => {
    expect(fold(lineDiff('a\nb\nc\nd\ne', 'a\nb\nc\nd\ne'), 1)).toHaveLength(5);
  });
});
