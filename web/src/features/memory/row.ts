import type { BadgeTone } from '../../shared/ui/Badge';
import type { MemoryState, MemorySummary } from './queries';

export const STATE_TONES: Readonly<Record<MemoryState, BadgeTone>> = {
  active: 'ok',
  proposed: 'waiting',
  archived: 'neutral',
  rejected: 'blocked',
};

// The last name of a path, whatever separator it uses; a SKILL.md comes with its folder.
function fileName(path: string): string {
  const parts = path.split(/[/\\]/).filter((part) => part !== '');
  const last = parts.pop() ?? path;
  const folder = parts.pop();
  return folder !== undefined && last.toLowerCase() === 'skill.md' ? `${folder}/${last}` : last;
}

// An interactive Claude Code session writes as claude-code:KEY, KEY being its project or none.
const CLAUDE_CODE_PREFIX = 'claude-code:';

// Where the entry comes from: person, file, import, Claude Code session, or agent run or session.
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
  const writer = entry.proposedBy ?? '';
  if (writer.startsWith(CLAUDE_CODE_PREFIX)) {
    const project = writer.slice(CLAUDE_CODE_PREFIX.length);
    return project === '' || project === 'none' ? 'Claude Code' : `Claude Code (${project})`;
  }
  return writer === '' ? 'Agent' : `Agent (${writer})`;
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
