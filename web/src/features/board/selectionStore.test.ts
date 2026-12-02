import { renderHook } from '@testing-library/react';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { selection, useClearSelectionOn } from './selectionStore';

const ORDER = ['A-1', 'A-2', 'A-3', 'A-4', 'A-5'];

describe('selection store', () => {
  beforeEach(() => {
    selection.clear();
  });

  it('toggles one key and tells its listeners', () => {
    const listener = vi.fn();
    const stop = selection.subscribe(listener);
    selection.toggle('A-2');
    expect(selection.has('A-2')).toBe(true);
    expect(selection.getSnapshot()).toEqual(['A-2']);
    selection.toggle('A-2');
    expect(selection.has('A-2')).toBe(false);
    expect(listener).toHaveBeenCalledTimes(2);
    stop();
  });

  it('selects a range from the anchor in either direction', () => {
    selection.toggle('A-2');
    selection.range('A-4', ORDER);
    expect(selection.getSnapshot()).toEqual(['A-2', 'A-3', 'A-4']);
    selection.clear();
    selection.toggle('A-4');
    selection.range('A-2', ORDER);
    expect(new Set(selection.getSnapshot())).toEqual(new Set(['A-2', 'A-3', 'A-4']));
  });

  it('toggles instead when the anchor is not in the column', () => {
    selection.toggle('B-1');
    selection.range('A-3', ORDER);
    expect(selection.getSnapshot()).toEqual(['B-1', 'A-3']);
  });

  it('keeps only the keys still on the board', () => {
    selection.replace(['A-1', 'A-2']);
    selection.retain(new Set(['A-2', 'A-9']));
    expect(selection.getSnapshot()).toEqual(['A-2']);
  });

  it('clears when the board or the filter changes and when the board goes away', () => {
    const { rerender, unmount } = renderHook(
      ({ scope }) => {
        useClearSelectionOn(scope);
      },
      { initialProps: { scope: 'board:{}' } },
    );
    selection.toggle('A-1');
    rerender({ scope: 'board:{"labels":["x"]}' });
    expect(selection.getSnapshot()).toEqual([]);
    selection.toggle('A-1');
    unmount();
    expect(selection.getSnapshot()).toEqual([]);
  });
});
