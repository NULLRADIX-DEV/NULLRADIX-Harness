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

export class FolderPickError extends Error {}

// The folder the person picks in the system dialog; null when they cancel.
export async function pickFolder(start: string | null): Promise<string | null> {
  const invoke = shellInvoke();
  if (invoke === null) throw new FolderPickError('This page is not shown by the desktop app.');
  let chosen: unknown;
  try {
    chosen = await invoke('pick_folder', { start });
  } catch (error) {
    throw new FolderPickError(typeof error === 'string' ? error : 'The folder dialog failed.');
  }
  if (chosen === null || chosen === undefined) return null;
  if (typeof chosen !== 'string') throw new FolderPickError('The folder dialog gave no folder.');
  return chosen;
}
