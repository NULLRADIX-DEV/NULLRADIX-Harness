import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { POPOVER_CLASS } from '../../shared/ui/popover';
import { SEQUENCE_MS, ShortcutRegistry } from './shortcuts';

function press(registry: ShortcutRegistry, key: string, init: KeyboardEventInit = {}) {
  const event = new KeyboardEvent('keydown', { key, cancelable: true, bubbles: true, ...init });
  registry.handle(event);
  return event;
}

function pressIn(registry: ShortcutRegistry, element: HTMLElement, key: string) {
  document.body.append(element);
  const event = new KeyboardEvent('keydown', { key, cancelable: true, bubbles: true });
  Object.defineProperty(event, 'target', { value: element });
  registry.handle(event);
  element.remove();
  return event;
}

describe('ShortcutRegistry', () => {
  beforeEach(() => {
    vi.useFakeTimers();
  });

  afterEach(() => {
    vi.useRealTimers();
  });

  it('runs a single key and stops its default', () => {
    const registry = new ShortcutRegistry();
    const run = vi.fn();
    registry.register({ keys: 'c', label: 'New', group: 'General', run });
    expect(press(registry, 'c').defaultPrevented).toBe(true);
    expect(press(registry, 'C', { shiftKey: true }).defaultPrevented).toBe(true);
    expect(run).toHaveBeenCalledTimes(2);
  });

  it('runs a sequence only when the second key follows in time', () => {
    const registry = new ShortcutRegistry();
    const run = vi.fn();
    registry.register({ keys: 'g b', label: 'Board', group: 'Go to', run });
    press(registry, 'g');
    vi.advanceTimersByTime(SEQUENCE_MS - 1);
    press(registry, 'b');
    expect(run).toHaveBeenCalledTimes(1);

    press(registry, 'g');
    vi.advanceTimersByTime(SEQUENCE_MS + 1);
    press(registry, 'b');
    expect(run).toHaveBeenCalledTimes(1);

    press(registry, 'b');
    expect(run).toHaveBeenCalledTimes(1);
  });

  it('drops a started sequence when another key comes between', () => {
    const registry = new ShortcutRegistry();
    const run = vi.fn();
    registry.register({ keys: 'g b', label: 'Board', group: 'Go to', run });
    press(registry, 'g');
    press(registry, 'x');
    press(registry, 'b');
    expect(run).not.toHaveBeenCalled();
  });

  it('ignores keys typed into fields, selects, editable text and open lists', () => {
    const registry = new ShortcutRegistry();
    const run = vi.fn();
    registry.register({ keys: 'c', label: 'New', group: 'General', run });
    const editable = document.createElement('div');
    editable.setAttribute('contenteditable', 'true');
    const list = document.createElement('div');
    list.setAttribute('role', 'listbox');
    const option = document.createElement('div');
    list.append(option);
    document.body.append(list);
    for (const element of [
      document.createElement('input'),
      document.createElement('textarea'),
      document.createElement('select'),
      editable,
    ]) {
      expect(pressIn(registry, element, 'c').defaultPrevented).toBe(false);
    }
    const inList = new KeyboardEvent('keydown', { key: 'c', cancelable: true });
    Object.defineProperty(inList, 'target', { value: option });
    registry.handle(inList);
    list.remove();
    expect(inList.defaultPrevented).toBe(false);
    expect(run).not.toHaveBeenCalled();
    expect(pressIn(registry, document.createElement('button'), 'c').defaultPrevented).toBe(true);
    expect(run).toHaveBeenCalledTimes(1);
  });

  it('leaves the keys on the buttons of a popover to the popover', () => {
    const registry = new ShortcutRegistry();
    const run = vi.fn();
    registry.register({ keys: 'c', label: 'New', group: 'General', run });
    const surface = document.createElement('div');
    surface.className = POPOVER_CLASS;
    const item = document.createElement('button');
    surface.append(item);
    expect(pressIn(registry, surface, 'c').defaultPrevented).toBe(false);
    document.body.append(surface);
    const event = new KeyboardEvent('keydown', { key: 'c', cancelable: true });
    Object.defineProperty(event, 'target', { value: item });
    registry.handle(event);
    surface.remove();
    expect(event.defaultPrevented).toBe(false);
    expect(run).not.toHaveBeenCalled();
  });

  it('ignores keys held with Ctrl, Cmd or Alt but not Shift', () => {
    const registry = new ShortcutRegistry();
    const run = vi.fn();
    registry.register({ keys: '?', label: 'Help', group: 'General', run });
    registry.register({ keys: 'c', label: 'New', group: 'General', run });
    press(registry, 'c', { ctrlKey: true });
    press(registry, 'c', { metaKey: true });
    press(registry, 'c', { altKey: true });
    expect(run).not.toHaveBeenCalled();
    press(registry, '?', { shiftKey: true });
    expect(run).toHaveBeenCalledTimes(1);
  });

  it('leaves keys to a handler that already took them and to open dialogs', () => {
    const registry = new ShortcutRegistry();
    const run = vi.fn();
    registry.register({ keys: 'c', label: 'New', group: 'General', run });
    const taken = new KeyboardEvent('keydown', { key: 'c', cancelable: true });
    taken.preventDefault();
    registry.handle(taken);
    const modal = document.createElement('div');
    modal.setAttribute('data-modal', '');
    document.body.append(modal);
    press(registry, 'c');
    modal.remove();
    expect(run).not.toHaveBeenCalled();
  });

  it('lets the latest registration win and stops after it is removed', () => {
    const registry = new ShortcutRegistry();
    const first = vi.fn();
    const second = vi.fn();
    registry.register({ keys: 'j', label: 'First', group: 'Inbox', run: first });
    const remove = registry.register({ keys: 'j', label: 'Second', group: 'Inbox', run: second });
    press(registry, 'j');
    expect(second).toHaveBeenCalledTimes(1);
    remove();
    press(registry, 'j');
    expect(first).toHaveBeenCalledTimes(1);
  });

  it('lists hints without handling their keys', () => {
    const registry = new ShortcutRegistry();
    registry.register({ keys: '', label: 'Search', group: 'General', shown: ['Ctrl', 'K'] });
    registry.register({ keys: 'g b', label: 'Board', group: 'Go to', run: vi.fn() });
    const listed = registry
      .getSnapshot()
      .map(({ label, caps, sequence }) => [label, caps, sequence]);
    expect(listed).toEqual([
      ['Search', ['Ctrl', 'K'], false],
      ['Board', ['G', 'B'], true],
    ]);
    expect(press(registry, 'k').defaultPrevented).toBe(false);
  });
});
