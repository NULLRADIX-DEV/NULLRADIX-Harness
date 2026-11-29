type Invoke = (command: string, args?: Record<string, unknown>) => Promise<unknown>;

// The call into the desktop shell; a plain browser has none.
function shellInvoke(): Invoke | null {
  const internals: unknown = Reflect.get(window, '__TAURI_INTERNALS__');
  if (typeof internals !== 'object' || internals === null) return null;
  const invoke: unknown = Reflect.get(internals, 'invoke');
  if (typeof invoke !== 'function') return null;
  return (command, args) => Promise.resolve(Reflect.apply(invoke, internals, [command, args]));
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
