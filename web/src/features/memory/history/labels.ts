import type { components } from '../../../shared/api/client';
import type { ChangeKind } from './queries';

type Actor = components['schemas']['MemoryActorDto'];

const CHANGES: Readonly<Record<ChangeKind, string>> = {
  edit: 'Edited',
  confirm: 'Confirmed',
  reject: 'Rejected',
  archive: 'Archived',
  restore: 'Brought back from archive',
  rollback: 'Restored an older version',
  sync: 'Synced',
  import: 'Imported',
};

export function changeLabel(change: ChangeKind): string {
  return CHANGES[change];
}

const CLAUDE_CODE = 'claude-code:';
const SYNC = 'sync:';
// The writer of the review dates an index run sets when linked code moved.
const CODE_MAP = 'code-map';

// Who made a change: the person, a sync, a Claude Code session, or the run or session of an agent.
export function actorLabel(actor: Actor): string {
  const id = actor.id ?? '';
  if (actor.kind === 'person') return 'Person';
  if (actor.kind === 'agent') {
    if (id === CODE_MAP) return 'Code map';
    return id.startsWith(SYNC) ? 'Sync' : `Agent (${id})`;
  }
  if (id.startsWith(CLAUDE_CODE)) {
    const project = id.slice(CLAUDE_CODE.length);
    return project === '' || project === 'none' ? 'Claude Code' : `Claude Code (${project})`;
  }
  return `Session (${id})`;
}
