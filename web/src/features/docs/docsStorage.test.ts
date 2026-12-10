import { afterEach, describe, expect, it, vi } from 'vitest';
import { docsWidthsSetting, readToggled, saveToggled } from './docsStorage';

afterEach(() => {
  vi.restoreAllMocks();
});

describe('open folders', () => {
  it('keeps the folders that differ from the default per board', () => {
    saveToggled('b1', new Set(['dir:docs/adr']));
    expect(readToggled('b1')).toEqual(new Set(['dir:docs/adr']));
    expect(readToggled('b2')).toEqual(new Set());
    expect(window.localStorage.getItem('nullradix-docs-open-b1')).toBe('["dir:docs/adr"]');
  });

  it('forgets the key once every folder is back to the default', () => {
    saveToggled('b1', new Set(['dir:docs']));
    saveToggled('b1', new Set());
    expect(window.localStorage.getItem('nullradix-docs-open-b1')).toBeNull();
  });

  it.each(['junk', '{"a":1}', '"text"', '[1,2]', ''])('reads %j as the default', (raw) => {
    window.localStorage.setItem('nullradix-docs-open-b1', raw);
    expect(readToggled('b1')).toEqual(new Set());
  });

  it('keeps the strings of a list that holds other values too', () => {
    window.localStorage.setItem('nullradix-docs-open-b1', '["dir:a",1,null]');
    expect(readToggled('b1')).toEqual(new Set(['dir:a']));
  });

  it('works while the storage is blocked', () => {
    vi.spyOn(Storage.prototype, 'getItem').mockImplementation(() => {
      throw new Error('blocked');
    });
    vi.spyOn(Storage.prototype, 'setItem').mockImplementation(() => {
      throw new Error('blocked');
    });
    expect(readToggled('b1')).toEqual(new Set());
    expect(() => {
      saveToggled('b1', new Set(['dir:a']));
    }).not.toThrow();
  });
});

describe('column widths', () => {
  const STORED = 'nullradix-docs-widths';

  it('reads both widths', () => {
    window.localStorage.setItem(STORED, '{"tree":320,"tools":300}');
    expect(docsWidthsSetting.get()).toEqual({ tree: 320, tools: 300 });
  });

  it('keeps one width when the other is missing', () => {
    window.localStorage.setItem(STORED, '{"tree":320}');
    expect(docsWidthsSetting.get()).toEqual({ tree: 320, tools: null });
  });

  it.each([
    ['{"tree":199,"tools":219}', { tree: null, tools: null }],
    ['{"tree":521,"tools":521}', { tree: null, tools: null }],
    ['{"tree":200,"tools":220}', { tree: 200, tools: 220 }],
    ['{"tree":520,"tools":520}', { tree: 520, tools: 520 }],
    ['{"tree":300.5,"tools":"300"}', { tree: null, tools: null }],
    ['junk', { tree: null, tools: null }],
    ['null', { tree: null, tools: null }],
    ['7', { tree: null, tools: null }],
  ])('reads %j within the bounds only', (raw, expected) => {
    window.localStorage.setItem(STORED, raw);
    expect(docsWidthsSetting.get()).toEqual(expected);
  });

  it('removes the key when both widths are automatic', () => {
    docsWidthsSetting.set({ tree: 300, tools: null });
    expect(window.localStorage.getItem(STORED)).toBe('{"tree":300,"tools":null}');
    docsWidthsSetting.set({ tree: null, tools: null });
    expect(window.localStorage.getItem(STORED)).toBeNull();
  });
});
