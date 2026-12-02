import type { BadgeTone } from '../../shared/ui/Badge';
import type { MemoryState } from './queries';

export const STATE_TONES: Readonly<Record<MemoryState, BadgeTone>> = {
  active: 'ok',
  proposed: 'waiting',
  archived: 'neutral',
  rejected: 'blocked',
};

// Who wrote the entry: the person, or the run or session an agent proposed it from.
export function sourceLabel(entry: { origin: string; proposedBy?: string | null }): string {
  if (entry.origin !== 'agent') return 'Person';
  return entry.proposedBy == null || entry.proposedBy === ''
    ? 'Agent'
    : `Agent (${entry.proposedBy})`;
}
