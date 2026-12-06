import { act, renderHook } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { localSetting, localValue } from './localSetting';

const KEY = 'nullradix-test-value';

interface Box {
  size: number;
}

const BOX = {
  parse: (raw: string | null): Box | null => {
    const size = Number(raw);
    return raw !== null && Number.isInteger(size) ? { size } : null;
  },
  serialize: (value: Box | null) => (value === null ? null : String(value.size)),
};

afterEach(() => {
  vi.restoreAllMocks();
  window.localStorage.clear();
});

describe('localValue', () => {
  it('falls back for junk and a missing key', () => {
    const box = localValue(KEY, BOX);
    expect(box.get()).toBeNull();
    window.localStorage.setItem(KEY, 'junk');
    expect(box.get()).toBeNull();
    window.localStorage.setItem(KEY, '12');
    expect(box.get()).toEqual({ size: 12 });
  });

  it('keeps the value for the visit when the storage refuses it', () => {
    const box = localValue(KEY, BOX);
    vi.spyOn(Storage.prototype, 'setItem').mockImplementation(() => {
      throw new Error('blocked');
    });
    box.set({ size: 7 });
    expect(box.get()).toEqual({ size: 7 });
    expect(window.localStorage.getItem(KEY)).toBeNull();
  });

  it('survives a storage that throws on every access', () => {
    const box = localValue(KEY, BOX);
    vi.spyOn(Storage.prototype, 'getItem').mockImplementation(() => {
      throw new Error('blocked');
    });
    expect(box.get()).toBeNull();
  });

  it('removes the key when the codec serializes to null', () => {
    const box = localValue(KEY, BOX);
    box.set({ size: 9 });
    expect(window.localStorage.getItem(KEY)).toBe('9');
    box.set(null);
    expect(window.localStorage.getItem(KEY)).toBeNull();
  });

  it('returns the same object until the stored string changes', () => {
    const box = localValue(KEY, BOX);
    window.localStorage.setItem(KEY, '5');
    const first = box.get();
    expect(box.get()).toBe(first);
    window.localStorage.setItem(KEY, '6');
    expect(box.get()).not.toBe(first);
    expect(box.get()).toEqual({ size: 6 });
  });

  it('renders again when the value is set', () => {
    const box = localValue(KEY, BOX);
    const { result } = renderHook(() => box.use());
    expect(result.current).toBeNull();
    act(() => {
      box.set({ size: 3 });
    });
    expect(result.current).toEqual({ size: 3 });
  });
});

describe('localSetting', () => {
  it('accepts only the listed values', () => {
    const colour = localSetting(KEY, ['red', 'blue'] as const, 'red');
    window.localStorage.setItem(KEY, 'green');
    expect(colour.get()).toBe('red');
    colour.set('blue');
    expect(window.localStorage.getItem(KEY)).toBe('blue');
    expect(colour.get()).toBe('blue');
  });
});
