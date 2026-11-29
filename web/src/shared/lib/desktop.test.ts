import { afterEach, describe, expect, it, vi } from 'vitest';
import { FolderPickError, canPickFolder, pickFolder } from './desktop';

function shellReplies(
  invoke: (command: string, args?: Record<string, unknown>) => Promise<unknown>,
) {
  Reflect.set(window, '__TAURI_INTERNALS__', { invoke });
}

describe('the folder dialog of the desktop shell', () => {
  afterEach(() => {
    Reflect.deleteProperty(window, '__TAURI_INTERNALS__');
  });

  it('is not there in a plain browser', async () => {
    expect(canPickFolder()).toBe(false);
    await expect(pickFolder(null)).rejects.toThrow(FolderPickError);
  });

  it('is not taken for a page that only has a similar name', () => {
    Reflect.set(window, '__TAURI_INTERNALS__', { invoke: 'no function' });
    expect(canPickFolder()).toBe(false);
    Reflect.set(window, '__TAURI_INTERNALS__', 'text');
    expect(canPickFolder()).toBe(false);
  });

  it('asks the shell for a folder and returns the one picked', async () => {
    const invoke = vi.fn(() => Promise.resolve('C:/work'));
    shellReplies(invoke);
    expect(canPickFolder()).toBe(true);
    await expect(pickFolder('D:/start')).resolves.toBe('C:/work');
    expect(invoke).toHaveBeenCalledWith('pick_folder', { start: 'D:/start' });
  });

  it('returns null when the person cancels', async () => {
    shellReplies(() => Promise.resolve(null));
    await expect(pickFolder(null)).resolves.toBeNull();
  });

  it('passes on the reason the shell gives', async () => {
    shellReplies(() => Promise.reject(new Error('not allowed')));
    await expect(pickFolder(null)).rejects.toThrow('The folder dialog failed.');
    // the shell rejects with the plain text of its error
    // eslint-disable-next-line @typescript-eslint/prefer-promise-reject-errors
    shellReplies(() => Promise.reject('This window is not signed in.'));
    await expect(pickFolder(null)).rejects.toThrow('This window is not signed in.');
  });

  it('refuses an answer that is no folder name', async () => {
    shellReplies(() => Promise.resolve(42));
    await expect(pickFolder(null)).rejects.toThrow('The folder dialog gave no folder.');
  });
});
