import { act, renderHook } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { foldKey, useFoldedColumns } from './foldedColumns';

afterEach(() => {
  vi.restoreAllMocks();
  window.localStorage.clear();
});

describe('useFoldedColumns', () => {
  it('starts with done and not-needed folded', () => {
    const { result } = renderHook(() => useFoldedColumns('b1'));
    expect([...result.current[0]].sort()).toEqual(['done', 'not-needed']);
  });

  it('remembers the choice per board', () => {
    const first = renderHook(() => useFoldedColumns('b1'));
    act(() => {
      first.result.current[1]('done');
      first.result.current[1]('blocked');
    });
    first.unmount();
    const again = renderHook(() => useFoldedColumns('b1'));
    expect([...again.result.current[0]].sort()).toEqual(['blocked', 'not-needed']);
    const other = renderHook(() => useFoldedColumns('b2'));
    expect([...other.result.current[0]].sort()).toEqual(['done', 'not-needed']);
  });

  it('works when the storage throws', () => {
    vi.spyOn(Storage.prototype, 'getItem').mockImplementation(() => {
      throw new Error('blocked');
    });
    vi.spyOn(Storage.prototype, 'setItem').mockImplementation(() => {
      throw new Error('blocked');
    });
    const { result } = renderHook(() => useFoldedColumns('b1'));
    expect(result.current[0].has('done')).toBe(true);
    act(() => {
      result.current[1]('done');
    });
    expect(result.current[0].has('done')).toBe(false);
  });

  it('falls back to the default on stored junk', () => {
    window.localStorage.setItem(foldKey('b1'), '{oops');
    const { result } = renderHook(() => useFoldedColumns('b1'));
    expect(result.current[0].has('not-needed')).toBe(true);
  });
});
