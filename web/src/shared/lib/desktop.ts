type Invoke = (command: string, args?: Record<string, unknown>) => Promise<unknown>;

// The call into the desktop shell; a plain browser has none.
function shellInvoke(): Invoke | null {
  const internals: unknown = Reflect.get(window, '__TAURI_INTERNALS__');
  if (typeof internals !== 'object' || internals === null) return null;
  const invoke: unknown = Reflect.get(internals, 'invoke');
  if (typeof invoke !== 'function') return null;
  return (command, args) => Promise.resolve(Reflect.apply(invoke, internals, [command, args]));
}

// Whether the desktop app shows this page.
export function inDesktopShell(): boolean {
  return shellInvoke() !== null;
}

// Whether the desktop app shows the page and can ask for a folder.
export function canPickFolder(): boolean {
  return shellInvoke() !== null;
}

// The shell answered and said why there is no folder.
export class FolderPickError extends Error {}

// The shell did not take the call: this window may not ask, so the page stops offering the dialog.
export class FolderUnavailableError extends FolderPickError {}

// The command refuses with a code and a message; Tauri's own refusals are plain text.
function refusalText(error: unknown): string | null {
  if (typeof error !== 'object' || error === null) return null;
  const code: unknown = Reflect.get(error, 'code');
  const message: unknown = Reflect.get(error, 'message');
  return typeof code === 'string' && typeof message === 'string' ? message : null;
}

// The folder the person picks in the system dialog; null when they cancel.
export async function pickFolder(start: string | null): Promise<string | null> {
  const invoke = shellInvoke();
  if (invoke === null) {
    throw new FolderUnavailableError('This page is not shown by the desktop app.');
  }
  let chosen: unknown;
  try {
    chosen = await invoke('pick_folder', { start });
  } catch (error) {
    const refusal = refusalText(error);
    if (refusal === null) {
      throw new FolderUnavailableError('The folder dialog is not available in this window.');
    }
    throw new FolderPickError(refusal);
  }
  if (chosen === null || chosen === undefined) return null;
  if (typeof chosen !== 'string') throw new FolderPickError('The folder dialog gave no folder.');
  return chosen;
}

export type WorktreeTarget = 'code' | 'terminal' | 'folder';

// Whether the desktop app shows the page and can open worktrees.
export function canOpenWorktree(): boolean {
  return shellInvoke() !== null;
}

// The shell answered and said why the worktree did not open.
export class WorktreeOpenError extends Error {}

// The shell did not take the call: this window may not open worktrees.
export class WorktreeUnavailableError extends WorktreeOpenError {}

// Opens the worktree of the ticket; the shell asks the daemon where it lies.
export async function openWorktree(ticket: string, target: WorktreeTarget): Promise<void> {
  const invoke = shellInvoke();
  if (invoke === null) {
    throw new WorktreeUnavailableError('This page is not shown by the desktop app.');
  }
  try {
    await invoke('open_worktree', { ticket, target });
  } catch (error) {
    const refusal = refusalText(error);
    if (refusal === null) {
      throw new WorktreeUnavailableError('Opening the worktree is not available in this window.');
    }
    throw new WorktreeOpenError(refusal);
  }
}

export type DocTarget = 'code' | 'folder';

// Whether the desktop app shows the page and can open documents.
export function canOpenDoc(): boolean {
  return shellInvoke() !== null;
}

// The shell answered and said why the document did not open.
export class DocOpenError extends Error {}

// The shell did not take the call: this window may not open documents.
export class DocOpenUnavailableError extends DocOpenError {}

// Opens the document of the board; the shell asks the daemon where the checkout lies.
export async function openDoc(
  project: string,
  board: string,
  path: string,
  target: DocTarget,
): Promise<void> {
  const invoke = shellInvoke();
  if (invoke === null) {
    throw new DocOpenUnavailableError('This page is not shown by the desktop app.');
  }
  try {
    await invoke('open_doc', { project, board, path, target });
  } catch (error) {
    const refusal = refusalText(error);
    if (refusal === null) {
      throw new DocOpenUnavailableError('Opening a document is not available in this window.');
    }
    throw new DocOpenError(refusal);
  }
}

export interface UpdateNote {
  readonly version: string;
  // Markdown of the release; empty when the release has none.
  readonly notes: string;
}

export interface UpdateNotice {
  // An update found and not put off with "Later".
  readonly available: UpdateNote | null;
  // What the last update changed, until the person has seen it.
  readonly installed: UpdateNote | null;
  readonly installing: boolean;
}

// The shell answered and said why the update call did not work.
export class UpdateShellError extends Error {}

// The shell did not take the call: this window may not ask, or the shell is older than the page.
export class UpdateUnavailableError extends UpdateShellError {}

// The shell offers another update than the one the install named; the page asks again.
export class UpdateOfferChangedError extends UpdateShellError {}

// Undefined in a plain browser, where there is no shell to ask.
async function updateCall(command: string, args?: Record<string, unknown>): Promise<unknown> {
  const invoke = shellInvoke();
  if (invoke === null) return undefined;
  try {
    return (await invoke(command, args)) ?? null;
  } catch (error) {
    const refusal = refusalText(error);
    if (refusal === null) {
      throw new UpdateUnavailableError('Updates are not available in this window.');
    }
    if (field(error, 'code') === 'newer-offer') throw new UpdateOfferChangedError(refusal);
    throw new UpdateShellError(refusal);
  }
}

function field(value: unknown, name: string): unknown {
  return typeof value === 'object' && value !== null ? Reflect.get(value, name) : undefined;
}

function unreadable(): UpdateShellError {
  return new UpdateShellError('The desktop app sent an update notice the page cannot read.');
}

function readNote(value: unknown): UpdateNote | null {
  if (value === null) return null;
  const version = field(value, 'version');
  const notes = field(value, 'notes');
  if (typeof version !== 'string' || typeof notes !== 'string') throw unreadable();
  return { version, notes };
}

function readNotice(value: unknown): UpdateNotice {
  const installing = field(value, 'installing');
  if (typeof installing !== 'boolean') throw unreadable();
  return {
    available: readNote(field(value, 'available')),
    installed: readNote(field(value, 'installed')),
    installing,
  };
}

// What the desktop app knows about updates; null in a plain browser and in a shell without them.
export async function updateNotice(): Promise<UpdateNotice | null> {
  try {
    const notice = await updateCall('update_notice');
    return notice === undefined ? null : readNotice(notice);
  } catch (error) {
    if (error instanceof UpdateUnavailableError) return null;
    throw error;
  }
}

// Installs the version the dialog shows; the shell refuses when it offers another by now.
export async function installUpdate(version: string): Promise<void> {
  await updateCall('install_update', { version });
}

// "Later": the notice of this version stays away until the app starts again.
export async function dismissUpdate(version: string): Promise<void> {
  await updateCall('dismiss_update', { version });
}

// The person has seen what the last update changed.
export async function dismissWhatsNew(): Promise<void> {
  await updateCall('dismiss_whats_new');
}

// Whether the desktop app shows the page and tells about updates.
export function canAnnounceUpdates(): boolean {
  return shellInvoke() !== null;
}
