import { afterEach, describe, expect, it, vi } from 'vitest';
import {
  FolderPickError,
  FolderUnavailableError,
  WorktreeOpenError,
  WorktreeUnavailableError,
  canOpenWorktree,
  canPickFolder,
  openWorktree,
  pickFolder,
} from './desktop';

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
    await expect(pickFolder(null)).rejects.toThrow(FolderUnavailableError);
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

  it('passes on the message the shell gives with its code', async () => {
    shellReplies(
      vi.fn().mockRejectedValue({ code: 'not-signed-in', message: 'Choose Reconnect first.' }),
    );
    const failure = await pickFolder(null).catch((error: unknown) => error);
    expect(failure).toBeInstanceOf(FolderPickError);
    expect(failure).not.toBeInstanceOf(FolderUnavailableError);
    expect(failure).toHaveProperty('message', 'Choose Reconnect first.');
  });

  it('reads a refusal without a code as the window not being allowed to ask', async () => {
    shellReplies(vi.fn().mockRejectedValue('pick_folder not allowed on window main'));
    await expect(pickFolder(null)).rejects.toThrow(FolderUnavailableError);
    shellReplies(() => Promise.reject(new Error('internal')));
    await expect(pickFolder(null)).rejects.toThrow('The folder dialog is not available');
  });

  it('refuses an answer that is no folder name', async () => {
    shellReplies(() => Promise.resolve(42));
    await expect(pickFolder(null)).rejects.toThrow('The folder dialog gave no folder.');
  });
});

describe('opening a worktree through the desktop shell', () => {
  afterEach(() => {
    Reflect.deleteProperty(window, '__TAURI_INTERNALS__');
  });

  it('is not there in a plain browser', async () => {
    expect(canOpenWorktree()).toBe(false);
    await expect(openWorktree('ARC-0001', 'code')).rejects.toThrow(WorktreeUnavailableError);
  });

  it('names only the ticket and the place', async () => {
    const invoke = vi.fn(() => Promise.resolve(null));
    shellReplies(invoke);
    expect(canOpenWorktree()).toBe(true);
    await openWorktree('ARC-0001', 'terminal');
    expect(invoke).toHaveBeenCalledWith('open_worktree', {
      ticket: 'ARC-0001',
      target: 'terminal',
    });
  });

  it('passes on the message the shell gives with its code', async () => {
    shellReplies(vi.fn().mockRejectedValue({ code: 'not-opened', message: 'The folder is gone.' }));
    const failure = await openWorktree('ARC-0001', 'folder').catch((error: unknown) => error);
    expect(failure).toBeInstanceOf(WorktreeOpenError);
    expect(failure).not.toBeInstanceOf(WorktreeUnavailableError);
    expect(failure).toHaveProperty('message', 'The folder is gone.');
  });

  it('reads a refusal without a code as the window not being allowed to ask', async () => {
    shellReplies(vi.fn().mockRejectedValue('open_worktree not allowed on window main'));
    await expect(openWorktree('ARC-0001', 'code')).rejects.toThrow(WorktreeUnavailableError);
  });
});
