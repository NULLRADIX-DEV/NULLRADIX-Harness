import type { DuplicateEntry } from './queries';

// Where an entry lives: General, a project by key or a project and its board.
export function areaOf(entry: DuplicateEntry, boardName: (id: string) => string): string {
  if (entry.scope === 'global') return 'General';
  const project = entry.projectKey ?? 'Project';
  if (entry.scope === 'project' || entry.boardId === null || entry.boardId === undefined) {
    return project;
  }
  return `${project} / ${boardName(entry.boardId)}`;
}

// The entry a cluster keeps unless the person chooses another: the first, which is General's.
export function defaultKeeper(entries: readonly DuplicateEntry[]): string {
  return entries[0]?.id ?? '';
}

// A copy that is not in General can be lifted to it; a cluster of General entries cannot.
export function canLift(entries: readonly DuplicateEntry[]): boolean {
  return entries.some((entry) => entry.scope !== 'global');
}

// The entries the keeper stays with: every other one of the cluster.
export function othersOf(
  entries: readonly DuplicateEntry[],
  keeperId: string,
): readonly DuplicateEntry[] {
  return entries.filter((entry) => entry.id !== keeperId);
}

// The General entry a lift keeps: the one that stays if it is in General, else any in the group.
export function generalOf(
  entries: readonly DuplicateEntry[],
  keeperId: string,
): DuplicateEntry | undefined {
  return (
    entries.find((entry) => entry.id === keeperId && entry.scope === 'global') ??
    entries.find((entry) => entry.scope === 'global')
  );
}

// How many entries an action archives: a lifted project copy is archived as well as the others.
export function archiveCount(
  entries: readonly DuplicateEntry[],
  keeperId: string,
  action: 'merge' | 'lift',
): number {
  if (action === 'merge' || generalOf(entries, keeperId) !== undefined) {
    return Math.max(0, entries.length - 1);
  }
  return entries.length;
}

// The entry that stays applies wherever the others do: everywhere, in their project, or board.
export function keeperCovers(keeper: DuplicateEntry, others: readonly DuplicateEntry[]): boolean {
  if (keeper.scope === 'global') return true;
  return others.every((other) => {
    if (keeper.scope === 'board')
      return other.scope === 'board' && other.boardId === keeper.boardId;
    return other.scope !== 'global' && other.projectId === keeper.projectId;
  });
}

// What the entries that follow a file get told: archiving them leaves the file alone.
export function hasFileEntries(entries: readonly DuplicateEntry[]): boolean {
  return entries.some((entry) => entry.fromFile);
}
