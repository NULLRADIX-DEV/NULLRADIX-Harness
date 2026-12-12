import { afterEach, describe, expect, it, vi } from 'vitest';
import {
  UpdateOfferChangedError,
  UpdateShellError,
  UpdateUnavailableError,
  canAnnounceUpdates,
  dismissUpdate,
  dismissWhatsNew,
  installUpdate,
  updateNotice,
  FolderPickError,
  FolderUnavailableError,
  DocOpenError,
  DocOpenUnavailableError,
  WorktreeOpenError,
  WorktreeUnavailableError,
  canOpenDoc,
  canOpenWorktree,
  canPickFolder,
  openDoc,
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

describe('opening a document through the desktop shell', () => {
  afterEach(() => {
    Reflect.deleteProperty(window, '__TAURI_INTERNALS__');
  });

  it('is not there in a plain browser', async () => {
    expect(canOpenDoc()).toBe(false);
    await expect(openDoc('p', 'b', 'GLOSSARY.md', 'code')).rejects.toThrow(DocOpenUnavailableError);
  });

  it('names the board, the path and the place, never a folder', async () => {
    const invoke = vi.fn(() => Promise.resolve(null));
    shellReplies(invoke);
    expect(canOpenDoc()).toBe(true);
    await openDoc('p-1', 'b-1', 'docs/adr/0001-a.md', 'folder');
    expect(invoke).toHaveBeenCalledWith('open_doc', {
      project: 'p-1',
      board: 'b-1',
      path: 'docs/adr/0001-a.md',
      target: 'folder',
    });
  });

  it('passes on the message the shell gives with its code', async () => {
    shellReplies(
      vi.fn().mockRejectedValue({ code: 'not-opened', message: 'The document is gone.' }),
    );
    const failure = await openDoc('p', 'b', 'GLOSSARY.md', 'code').catch((error: unknown) => error);
    expect(failure).toBeInstanceOf(DocOpenError);
    expect(failure).not.toBeInstanceOf(DocOpenUnavailableError);
    expect(failure).toHaveProperty('message', 'The document is gone.');
  });

  it('reads a refusal without a code as the window not being allowed to ask', async () => {
    shellReplies(vi.fn().mockRejectedValue('open_doc not allowed on window main'));
    await expect(openDoc('p', 'b', 'GLOSSARY.md', 'code')).rejects.toThrow(DocOpenUnavailableError);
  });
});

describe('update calls of the desktop shell', () => {
  afterEach(() => {
    Reflect.deleteProperty(window, '__TAURI_INTERNALS__');
  });

  const NOTICE = {
    available: { version: '0.9.0', notes: 'Fixed' },
    installed: null,
    installing: false,
  };

  it('are no-ops and a missing notice in a plain browser', async () => {
    expect(canAnnounceUpdates()).toBe(false);
    await expect(updateNotice()).resolves.toBeNull();
    await expect(installUpdate('0.9.0')).resolves.toBeUndefined();
    await expect(dismissUpdate('0.9.0')).resolves.toBeUndefined();
    await expect(dismissWhatsNew()).resolves.toBeUndefined();
  });

  it('read the notice the shell gives', async () => {
    const invoke = vi.fn(() => Promise.resolve(NOTICE));
    shellReplies(invoke);
    expect(canAnnounceUpdates()).toBe(true);
    await expect(updateNotice()).resolves.toEqual(NOTICE);
    expect(invoke).toHaveBeenCalledWith('update_notice', undefined);
  });

  it('read a note installed and an install under way', async () => {
    const answer = {
      available: null,
      installed: { version: '0.8.0', notes: '' },
      installing: true,
    };
    shellReplies(() => Promise.resolve(answer));
    await expect(updateNotice()).resolves.toEqual(answer);
  });

  it('refuse a notice of another shape', async () => {
    for (const answer of [
      null,
      'text',
      {},
      { ...NOTICE, installing: 'no' },
      { ...NOTICE, available: { version: 9, notes: '' } },
      { ...NOTICE, installed: { version: '1' } },
      { available: null, installing: false },
    ]) {
      shellReplies(() => Promise.resolve(answer));
      await expect(updateNotice()).rejects.toThrow(UpdateShellError);
    }
  });

  it('name only the version for the install and Later, nothing for the other commands', async () => {
    const invoke = vi.fn(() => Promise.resolve(null));
    shellReplies(invoke);
    await installUpdate('0.9.0');
    await dismissUpdate('0.9.0');
    await dismissWhatsNew();
    expect(invoke.mock.calls).toEqual([
      ['install_update', { version: '0.9.0' }],
      ['dismiss_update', { version: '0.9.0' }],
      ['dismiss_whats_new', undefined],
    ]);
  });

  it('pass on the message the shell gives with its code', async () => {
    shellReplies(vi.fn().mockRejectedValue({ code: 'nothing-found', message: 'No update.' }));
    const failure = await installUpdate('0.9.0').catch((error: unknown) => error);
    expect(failure).toBeInstanceOf(UpdateShellError);
    expect(failure).not.toBeInstanceOf(UpdateUnavailableError);
    expect(failure).toHaveProperty('message', 'No update.');
    await expect(updateNotice()).rejects.toThrow('No update.');
  });

  it('tell an install of another version than on offer from other refusals', async () => {
    shellReplies(
      vi.fn().mockRejectedValue({ code: 'newer-offer', message: 'A newer update came in.' }),
    );
    const failure = await installUpdate('0.9.0').catch((error: unknown) => error);
    expect(failure).toBeInstanceOf(UpdateOfferChangedError);
    expect(failure).toBeInstanceOf(UpdateShellError);
    expect(failure).toHaveProperty('message', 'A newer update came in.');
    shellReplies(vi.fn().mockRejectedValue({ code: 'nothing-found', message: 'No update.' }));
    expect(await installUpdate('0.9.0').catch((error: unknown) => error)).not.toBeInstanceOf(
      UpdateOfferChangedError,
    );
  });

  it('read a refusal without a code as a shell that has no updates', async () => {
    shellReplies(vi.fn().mockRejectedValue('update_notice not allowed on window main'));
    await expect(updateNotice()).resolves.toBeNull();
    await expect(installUpdate('0.9.0')).rejects.toThrow(UpdateUnavailableError);
    await expect(dismissUpdate('0.9.0')).rejects.toThrow(UpdateUnavailableError);
    await expect(dismissWhatsNew()).rejects.toThrow(UpdateUnavailableError);
  });
});
