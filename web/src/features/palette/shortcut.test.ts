import { describe, expect, it } from 'vitest';
import { isPaletteShortcut } from './shortcut';

function key(init: KeyboardEventInit, handled = false): KeyboardEvent {
  const event = new KeyboardEvent('keydown', { cancelable: true, ...init });
  if (handled) event.preventDefault();
  return event;
}

describe('isPaletteShortcut', () => {
  it('takes Ctrl+K and Cmd+K in either case', () => {
    expect(isPaletteShortcut(key({ key: 'k', ctrlKey: true }))).toBe(true);
    expect(isPaletteShortcut(key({ key: 'K', metaKey: true }))).toBe(true);
  });

  it('leaves other combinations alone', () => {
    expect(isPaletteShortcut(key({ key: 'k' }))).toBe(false);
    expect(isPaletteShortcut(key({ key: 'k', ctrlKey: true, shiftKey: true }))).toBe(false);
    expect(isPaletteShortcut(key({ key: 'k', ctrlKey: true, altKey: true }))).toBe(false);
    expect(isPaletteShortcut(key({ key: 'j', ctrlKey: true }))).toBe(false);
  });

  it('leaves the keys to a field that already handled them', () => {
    expect(isPaletteShortcut(key({ key: 'k', ctrlKey: true }, true))).toBe(false);
  });
});
