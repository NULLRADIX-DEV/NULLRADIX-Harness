import { act, render, screen } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { localListSetting } from './localListSetting';

const KEY = 'nullradix-test-list';
const VALUES = ['a', 'b', 'c'] as const;

afterEach(() => {
  vi.restoreAllMocks();
});

function shown(setting: ReturnType<typeof localListSetting<(typeof VALUES)[number]>>) {
  function Probe() {
    return <p>{setting.use().join(',') || 'none'}</p>;
  }
  return <Probe />;
}

describe('localListSetting', () => {
  it('starts empty and keeps what is set in this browser', () => {
    const setting = localListSetting(KEY, VALUES);
    expect(setting.get()).toEqual([]);
    setting.set(['b', 'a']);
    expect(window.localStorage.getItem(KEY)).toBe('["a","b"]');
    expect(localListSetting(KEY, VALUES).get()).toEqual(['a', 'b']);
  });

  it('ignores unknown entries and text that is not a list', () => {
    window.localStorage.setItem(KEY, '["a","zzz",3,"c","a"]');
    expect(localListSetting(KEY, VALUES).get()).toEqual(['a', 'c']);
    window.localStorage.setItem(KEY, '{"a":1}');
    expect(localListSetting(KEY, VALUES).get()).toEqual([]);
    window.localStorage.setItem(KEY, 'not json');
    expect(localListSetting(KEY, VALUES).get()).toEqual([]);
  });

  it('does not store unknown entries', () => {
    const setting = localListSetting(KEY, VALUES);
    setting.set(['a', 'zzz'] as unknown as typeof VALUES);
    expect(window.localStorage.getItem(KEY)).toBe('["a"]');
  });

  it('gives the same array while the stored text is the same', () => {
    window.localStorage.setItem(KEY, '["b"]');
    const setting = localListSetting(KEY, VALUES);
    expect(setting.get()).toBe(setting.get());
  });

  it('keeps the list for the visit while the storage refuses it', () => {
    const setting = localListSetting(KEY, VALUES);
    vi.spyOn(Storage.prototype, 'setItem').mockImplementation(() => {
      throw new Error('blocked');
    });
    setting.set(['c']);
    expect(setting.get()).toEqual(['c']);
    setting.set([]);
    expect(setting.get()).toEqual([]);
  });

  it('reads as empty when the storage cannot be read', () => {
    vi.spyOn(Storage.prototype, 'getItem').mockImplementation(() => {
      throw new Error('blocked');
    });
    expect(localListSetting(KEY, VALUES).get()).toEqual([]);
  });

  it('tells every reader that uses it', () => {
    const setting = localListSetting(KEY, VALUES);
    render(
      <>
        {shown(setting)}
        {shown(setting)}
      </>,
    );
    expect(screen.getAllByText('none')).toHaveLength(2);
    act(() => {
      setting.set(['a', 'c']);
    });
    expect(screen.getAllByText('a,c')).toHaveLength(2);
  });
});
