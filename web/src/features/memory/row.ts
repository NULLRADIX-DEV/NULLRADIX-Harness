import type { BadgeTone } from '../../shared/ui/Badge';
import type { MemoryState, MemorySummary } from './queries';

export const STATE_TONES: Readonly<Record<MemoryState, BadgeTone>> = {
  active: 'ok',
  proposed: 'waiting',
  archived: 'neutral',
  rejected: 'blocked',
};

// The last name of a path, whatever separator it uses.
function fileName(path: string): string {
  return (
    path
      .split(/[/\\]/)
      .filter((part) => part !== '')
      .pop() ?? path
  );
}

// Where the entry comes from: person, source file, import, or the run or session of an agent.
export function sourceLabel(entry: {
  origin: string;
  proposedBy?: string | null;
  sourcePath?: string | null;
}): string {
  if (entry.origin === 'import') return 'Import';
  if (entry.origin === 'file') {
    return entry.sourcePath == null || entry.sourcePath === ''
      ? 'File'
      : `File (${fileName(entry.sourcePath)})`;
  }
  if (entry.origin !== 'agent') return 'Person';
  return entry.proposedBy == null || entry.proposedBy === ''
    ? 'Agent'
    : `Agent (${entry.proposedBy})`;
}

// What a row says: the title, or for a slug title (no space) its summary, then the other muted.
export function rowText(entry: Pick<MemorySummary, 'title' | 'summary'>): {
  main: string;
  muted: string;
} {
  if (!entry.title.includes(' ') && entry.summary !== '') {
    return { main: entry.summary, muted: entry.title };
  }
  return { main: entry.title, muted: entry.summary };
}
