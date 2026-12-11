export type DiffKind = 'same' | 'removed' | 'added';

export interface DiffRow {
  kind: DiffKind;
  text: string;
}

// A run of unchanged lines the view leaves out.
export interface Folded {
  kind: 'folded';
  count: number;
}

// Common start and end lines stay; the middle is the original lines removed, then the new ones.
export function lineDiff(original: string, proposal: string): DiffRow[] {
  const before = original.split('\n');
  const after = proposal.split('\n');
  const limit = Math.min(before.length, after.length);
  let head = 0;
  while (head < limit && before[head] === after[head]) head += 1;
  let tail = 0;
  while (
    tail < limit - head &&
    before[before.length - 1 - tail] === after[after.length - 1 - tail]
  ) {
    tail += 1;
  }
  const rows = (kind: DiffKind, lines: readonly string[]): DiffRow[] =>
    lines.map((text) => ({ kind, text }));
  return [
    ...rows('same', before.slice(0, head)),
    ...rows('removed', before.slice(head, before.length - tail)),
    ...rows('added', after.slice(head, after.length - tail)),
    ...rows('same', before.slice(before.length - tail)),
  ];
}

export function hasChange(rows: readonly DiffRow[]): boolean {
  return rows.some((row) => row.kind !== 'same');
}

// Keeps `keep` unchanged lines next to the change and folds the rest of each end into one row.
export function fold(rows: readonly DiffRow[], keep: number): (DiffRow | Folded)[] {
  const first = rows.findIndex((row) => row.kind !== 'same');
  if (first < 0) return [...rows];
  const last = rows.findLastIndex((row) => row.kind !== 'same');
  const hiddenStart = first - keep;
  const hiddenEnd = rows.length - 1 - last - keep;
  return [
    ...(hiddenStart > 1 ? [{ kind: 'folded' as const, count: hiddenStart }] : []),
    ...rows.slice(
      hiddenStart > 1 ? hiddenStart : 0,
      hiddenEnd > 1 ? rows.length - hiddenEnd : rows.length,
    ),
    ...(hiddenEnd > 1 ? [{ kind: 'folded' as const, count: hiddenEnd }] : []),
  ];
}
