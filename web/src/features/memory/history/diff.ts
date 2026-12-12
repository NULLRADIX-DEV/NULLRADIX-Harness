import type { components } from '../../../shared/api/client';

export type Snapshot = components['schemas']['MemorySnapshotDto'];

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

// The table of the longest common run is only built for changes of this many cells or fewer.
export const LCS_CELLS_MAX = 250_000;

// Lines of the middle that both sides keep, found by the longest common subsequence.
function between(before: readonly string[], after: readonly string[]): DiffRow[] {
  const rows = (kind: DiffKind, lines: readonly string[]): DiffRow[] =>
    lines.map((text) => ({ kind, text }));
  const width = after.length + 1;
  if (before.length === 0 || after.length === 0 || (before.length + 1) * width > LCS_CELLS_MAX) {
    return [...rows('removed', before), ...rows('added', after)];
  }
  // length of the common run of the tails starting at each pair of lines
  const run = new Uint32Array((before.length + 1) * width);
  for (let i = before.length - 1; i >= 0; i -= 1) {
    for (let j = after.length - 1; j >= 0; j -= 1) {
      run[i * width + j] =
        before[i] === after[j]
          ? (run[(i + 1) * width + j + 1] ?? 0) + 1
          : Math.max(run[(i + 1) * width + j] ?? 0, run[i * width + j + 1] ?? 0);
    }
  }
  const out: DiffRow[] = [];
  let i = 0;
  let j = 0;
  while (i < before.length && j < after.length) {
    if (before[i] === after[j]) {
      out.push({ kind: 'same', text: before[i] ?? '' });
      i += 1;
      j += 1;
    } else if ((run[(i + 1) * width + j] ?? 0) >= (run[i * width + j + 1] ?? 0)) {
      out.push({ kind: 'removed', text: before[i] ?? '' });
      i += 1;
    } else {
      out.push({ kind: 'added', text: after[j] ?? '' });
      j += 1;
    }
  }
  return [...out, ...rows('removed', before.slice(i)), ...rows('added', after.slice(j))];
}

// A line diff: the common start and end are cut off first, so the table covers the change only.
export function bodyDiff(before: string, after: string): DiffRow[] {
  const oldLines = before.split('\n');
  const newLines = after.split('\n');
  const limit = Math.min(oldLines.length, newLines.length);
  let head = 0;
  while (head < limit && oldLines[head] === newLines[head]) head += 1;
  let tail = 0;
  while (
    tail < limit - head &&
    oldLines[oldLines.length - 1 - tail] === newLines[newLines.length - 1 - tail]
  ) {
    tail += 1;
  }
  const same = (lines: readonly string[]): DiffRow[] =>
    lines.map((text) => ({ kind: 'same', text }));
  return [
    ...same(oldLines.slice(0, head)),
    ...between(
      oldLines.slice(head, oldLines.length - tail),
      newLines.slice(head, newLines.length - tail),
    ),
    ...same(oldLines.slice(oldLines.length - tail)),
  ];
}

export function hasChange(rows: readonly DiffRow[]): boolean {
  return rows.some((row) => row.kind !== 'same');
}

// Keeps `keep` unchanged lines around each change and folds longer runs into one row.
export function fold(rows: readonly DiffRow[], keep: number): (DiffRow | Folded)[] {
  const near = new Array<boolean>(rows.length).fill(false);
  rows.forEach((row, index) => {
    if (row.kind === 'same') return;
    for (
      let at = Math.max(0, index - keep);
      at <= Math.min(rows.length - 1, index + keep);
      at += 1
    ) {
      near[at] = true;
    }
  });
  const out: (DiffRow | Folded)[] = [];
  let hidden: DiffRow[] = [];
  const flush = () => {
    // a single hidden line costs as much room as the row that says so
    if (hidden.length === 1) out.push(...hidden);
    else if (hidden.length > 1) out.push({ kind: 'folded', count: hidden.length });
    hidden = [];
  };
  rows.forEach((row, index) => {
    if (near[index] === true) {
      flush();
      out.push(row);
    } else {
      hidden.push(row);
    }
  });
  flush();
  return out;
}

export interface FieldChange {
  field: string;
  label: string;
  before: string;
  after: string;
}

const TIME = new Intl.DateTimeFormat(undefined, { dateStyle: 'medium', timeStyle: 'short' });

function time(value: number | null | undefined): string {
  return value == null ? 'none' : TIME.format(value);
}

function text(value: string | null | undefined): string {
  return value == null || value === '' ? 'none' : value;
}

function place(snapshot: Snapshot, names: ScopeNames): string {
  if (snapshot.scope === 'global') return 'Global';
  const project = names.project(snapshot.projectId ?? '');
  if (snapshot.scope === 'project') return project;
  return `${project} / ${names.board(snapshot.boardId ?? '')}`;
}

export interface ScopeNames {
  project: (id: string) => string;
  board: (id: string) => string;
}

// The fields of two states that differ, as text; the body has its own diff.
export function fieldChanges(before: Snapshot, after: Snapshot, names: ScopeNames): FieldChange[] {
  const pairs: [string, string, string, string][] = [
    ['title', 'Title', before.title, after.title],
    ['kind', 'Kind', before.kind, after.kind],
    ['state', 'State', before.state, after.state],
    ['scope', 'Scope', place(before, names), place(after, names)],
    ['tags', 'Tags', text(before.tags.join(', ')), text(after.tags.join(', '))],
    ['always', 'Always in prompts', before.always ? 'yes' : 'no', after.always ? 'yes' : 'no'],
    ['validFrom', 'Valid from', time(before.validFrom), time(after.validFrom)],
    ['validUntil', 'Valid until', time(before.validUntil), time(after.validUntil)],
    ['why', 'Why', text(before.why), text(after.why)],
    ['howToApply', 'How to apply', text(before.howToApply), text(after.howToApply)],
    ['description', 'Description', text(before.description), text(after.description)],
    ['reviewAt', 'Review on', time(before.reviewAt), time(after.reviewAt)],
    ['decisionNote', 'Decision note', text(before.decisionNote), text(after.decisionNote)],
  ];
  return pairs
    .filter(([, , old, now]) => old !== now)
    .map(([field, label, old, now]) => ({ field, label, before: old, after: now }));
}
