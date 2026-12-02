import type { MemoryKind, MemorySummary } from './queries';

interface KindGroup {
  id: string;
  label: string;
  kinds: readonly MemoryKind[];
}

// Rules first, so what binds a run is seen at a glance.
export const KIND_GROUPS: readonly KindGroup[] = [
  { id: 'rules', label: 'Rules', kinds: ['rule', 'constraint'] },
  { id: 'decisions', label: 'Decisions', kinds: ['decision'] },
  { id: 'knowledge', label: 'Knowledge', kinds: ['knowledge'] },
  { id: 'docs', label: 'Docs', kinds: ['doc'] },
  { id: 'experience', label: 'Experience', kinds: ['experience'] },
];

export interface EntryGroup {
  id: string;
  label: string;
  items: MemorySummary[];
}

export interface Section {
  id: string;
  // a heading only where several sections stand side by side
  title: string | null;
  groups: EntryGroup[];
}

// Entries by kind group in the order above; inside a group the order of the daemon stays.
function grouped(items: readonly MemorySummary[]): EntryGroup[] {
  return KIND_GROUPS.map((group) => ({
    id: group.id,
    label: group.label,
    items: group.kinds.flatMap((kind) => items.filter((item) => item.kind === kind)),
  })).filter((group) => group.items.length > 0);
}

export interface SectionOptions {
  // a search keeps the ranking of the daemon: no groups
  ranked: boolean;
  // a project area shows its boards below the entries of the project itself
  boards: boolean;
  boardLabel: (id: string) => string;
}

export function sectionsOf(items: readonly MemorySummary[], options: SectionOptions): Section[] {
  const flat = (id: string, title: string | null, list: readonly MemorySummary[]): Section => ({
    id,
    title,
    groups: options.ranked ? [{ id, label: '', items: [...list] }] : grouped(list),
  });
  if (!options.boards) return [flat('all', null, items)];
  const own = items.filter((item) => item.scope !== 'board');
  const byBoard = new Map<string, MemorySummary[]>();
  for (const item of items) {
    if (item.scope !== 'board' || item.boardId == null) continue;
    byBoard.set(item.boardId, [...(byBoard.get(item.boardId) ?? []), item]);
  }
  const boards = [...byBoard.entries()]
    .map(([id, list]) => ({ id, label: options.boardLabel(id), list }))
    .sort((left, right) => left.label.localeCompare(right.label));
  const several = boards.length > 0 && own.length > 0;
  return [
    ...(own.length > 0 ? [flat('project', several ? 'Whole project' : null, own)] : []),
    ...boards.map(({ id, label, list }) => flat(`board-${id}`, `Board ${label}`, list)),
  ];
}
