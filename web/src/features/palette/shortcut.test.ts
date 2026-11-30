import { describe, expect, it, vi } from 'vitest';
import { isPaletteShortcut, shortcutKeys, shortcutLabel, usesCommandKey } from './shortcut';

function key(init: KeyboardEventInit, handled = false): KeyboardEvent {
  const event = new KeyboardEvent('keydown', { cancelable: true, ...init });
  if (handled) event.preventDefault();
  return event;
}

describe('isPaletteShortcut', () => {
  it('takes Ctrl+K in either case and leaves Cmd+K alone off Apple systems', () => {
    expect(isPaletteShortcut(key({ key: 'k', ctrlKey: true }), false)).toBe(true);
    expect(isPaletteShortcut(key({ key: 'K', ctrlKey: true }), false)).toBe(true);
    expect(isPaletteShortcut(key({ key: 'k', metaKey: true }), false)).toBe(false);
  });

  it('takes Cmd+K on Apple systems and leaves Ctrl+K to the text field', () => {
    expect(isPaletteShortcut(key({ key: 'k', metaKey: true }), true)).toBe(true);
    expect(isPaletteShortcut(key({ key: 'k', ctrlKey: true }), true)).toBe(false);
    expect(isPaletteShortcut(key({ key: 'k', metaKey: true, ctrlKey: true }), true)).toBe(false);
  });

  it('leaves other combinations alone', () => {
    expect(isPaletteShortcut(key({ key: 'k' }), false)).toBe(false);
    expect(isPaletteShortcut(key({ key: 'k', ctrlKey: true, shiftKey: true }), false)).toBe(false);
    expect(isPaletteShortcut(key({ key: 'k', ctrlKey: true, altKey: true }), false)).toBe(false);
    expect(isPaletteShortcut(key({ key: 'j', ctrlKey: true }), false)).toBe(false);
  });

  it('leaves the keys to a field that already handled them', () => {
    expect(isPaletteShortcut(key({ key: 'k', ctrlKey: true }, true), false)).toBe(false);
  });
});

describe('usesCommandKey', () => {
  it('knows Apple systems by the user agent', () => {
    const agent = vi.spyOn(navigator, 'userAgent', 'get');
    agent.mockReturnValue('Mozilla/5.0 (Macintosh; Intel Mac OS X 15_1)');
    expect(usesCommandKey()).toBe(true);
    agent.mockReturnValue('Mozilla/5.0 (iPad; CPU OS 18_1 like Mac OS X)');
    expect(usesCommandKey()).toBe(true);
    agent.mockReturnValue('Mozilla/5.0 (Windows NT 10.0; Win64; x64)');
    expect(usesCommandKey()).toBe(false);
  });

  it('names the keys it takes', () => {
    expect([shortcutLabel(true), shortcutKeys(true)]).toEqual(['Cmd K', 'Meta+K']);
    expect([shortcutLabel(false), shortcutKeys(false)]).toEqual(['Ctrl K', 'Control+K']);
  });
});
