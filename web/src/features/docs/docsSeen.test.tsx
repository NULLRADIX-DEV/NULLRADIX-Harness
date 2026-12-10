import { act, renderHook } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { countNewer, newestModified, readSeen, saveSeen, useSeen, useVisitSeen } from './docsSeen';

const BOARD = 'board-1';
const KEY = `nullradix-docs-seen-${BOARD}`;
const at = (modifiedAt: number) => ({ modifiedAt });

afterEach(() => {
  vi.restoreAllMocks();
});

describe('the saved time', () => {
  it('is null before a first visit and for junk', () => {
    expect(readSeen(BOARD)).toBeNull();
    for (const junk of ['', 'abc', '-5', '1.5', 'NaN']) {
      window.localStorage.setItem(KEY, junk);
      expect(readSeen(BOARD)).toBeNull();
    }
  });

  it('keeps only the newer time, per board', () => {
    saveSeen(BOARD, 500);
    saveSeen(BOARD, 300);
    expect(readSeen(BOARD)).toBe(500);
    saveSeen(BOARD, 800);
    expect(window.localStorage.getItem(KEY)).toBe('800');
    expect(readSeen('board-2')).toBeNull();
  });

  it('is kept for the visit when the storage refuses it', () => {
    vi.spyOn(Storage.prototype, 'setItem').mockImplementation(() => {
      throw new Error('blocked');
    });
    saveSeen(BOARD, 700);
    expect(readSeen(BOARD)).toBe(700);
  });

  it('tells a reader when a newer time is saved', () => {
    const { result } = renderHook(() => useSeen(BOARD));
    expect(result.current).toBeNull();
    act(() => {
      saveSeen(BOARD, 900);
    });
    expect(result.current).toBe(900);
  });

  it('reads nothing without a board', () => {
    saveSeen(BOARD, 900);
    const { result } = renderHook(() => useSeen(null));
    expect(result.current).toBeNull();
  });
});

describe('counting', () => {
  it('finds the newest time', () => {
    expect(newestModified([])).toBeNull();
    expect(newestModified([at(3), at(9), at(5)])).toBe(9);
  });

  it('counts the documents after the saved time, none before a first visit', () => {
    const docs = [at(10), at(20), at(30)];
    expect(countNewer(docs, 20)).toBe(1);
    expect(countNewer(docs, 0)).toBe(3);
    expect(countNewer(docs, 30)).toBe(0);
    expect(countNewer(docs, null)).toBe(0);
  });
});

describe('the time of a visit', () => {
  it('marks nothing on a first visit and saves the newest time', () => {
    const { result } = renderHook(() => useVisitSeen(BOARD, [at(10), at(20)]));
    expect(result.current).toBe(20);
    expect(readSeen(BOARD)).toBe(20);
  });

  it('keeps the time the visit began with while the newest is saved', () => {
    saveSeen(BOARD, 10);
    const { result, rerender } = renderHook(({ docs }) => useVisitSeen(BOARD, docs), {
      initialProps: { docs: [at(10), at(30)] },
    });
    expect(result.current).toBe(10);
    expect(readSeen(BOARD)).toBe(30);
    rerender({ docs: [at(10), at(30), at(40)] });
    expect(result.current).toBe(10);
    expect(readSeen(BOARD)).toBe(40);
  });

  it('waits for the list and does not save before it is there', () => {
    interface Props {
      docs: { modifiedAt: number }[] | undefined;
    }
    const initialProps: Props = { docs: undefined };
    const { result, rerender } = renderHook(({ docs }: Props) => useVisitSeen(BOARD, docs), {
      initialProps,
    });
    expect(result.current).toBeNull();
    expect(readSeen(BOARD)).toBeNull();
    rerender({ docs: [at(5)] });
    expect(result.current).toBe(5);
  });

  it('counts a document that arrives after an empty first visit as new', () => {
    const { result, rerender } = renderHook(({ docs }) => useVisitSeen(BOARD, docs), {
      initialProps: { docs: [] as { modifiedAt: number }[] },
    });
    expect(result.current).toBe(0);
    rerender({ docs: [at(7)] });
    expect(result.current).toBe(0);
    expect(countNewer([at(7)], result.current)).toBe(1);
  });
});
