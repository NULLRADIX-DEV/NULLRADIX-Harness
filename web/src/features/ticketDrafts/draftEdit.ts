import {
  DRAFTS_MAX,
  DRAFT_STEPS_MAX,
  emptyRow,
  trimText,
  type DraftRow,
  type DraftStep,
} from './draftModel';

interface Waits {
  dependsOn: readonly number[];
}

// Whether `from` waiting for `to` closes a cycle: `to` already waits for `from`, or is it.
export function wouldCycle(drafts: readonly Waits[], from: number, to: number): boolean {
  if (from === to) return true;
  const seen = new Set<number>([to]);
  const open = [to];
  for (let at = open.pop(); at !== undefined; at = open.pop()) {
    for (const next of drafts[at]?.dependsOn ?? []) {
      if (next === from) return true;
      if (!seen.has(next)) {
        seen.add(next);
        open.push(next);
      }
    }
  }
  return false;
}

// Drops one draft; the others that name it lose the dependency, and later positions move up.
export function removeDraft(rows: readonly DraftRow[], index: number): DraftRow[] {
  return rows
    .filter((_, at) => at !== index)
    .map((row) => ({
      ...row,
      dependsOn: row.dependsOn.filter((at) => at !== index).map((at) => (at > index ? at - 1 : at)),
    }));
}

// An empty draft at the end; none beyond the daemon's limit.
export function addDraft(rows: readonly DraftRow[]): DraftRow[] {
  if (rows.length >= DRAFTS_MAX) return [...rows];
  const id = rows.reduce((last, row) => Math.max(last, row.id), -1) + 1;
  return [...rows, emptyRow(id)];
}

export type RowChange = Partial<Omit<DraftRow, 'id'>>;

export function changeRow(rows: readonly DraftRow[], index: number, change: RowChange): DraftRow[] {
  return rows.map((row, at) => (at === index ? { ...row, ...change } : row));
}

// Makes draft `from` wait for draft `to` or not; a cycle is refused.
export function setAfter(
  rows: readonly DraftRow[],
  from: number,
  to: number,
  waits: boolean,
): DraftRow[] {
  const row = rows[from];
  if (row === undefined || row.dependsOn.includes(to) === waits) return [...rows];
  if (waits && wouldCycle(rows, from, to)) return [...rows];
  const dependsOn = waits
    ? [...row.dependsOn, to].sort((a, b) => a - b)
    : row.dependsOn.filter((at) => at !== to);
  return changeRow(rows, from, { dependsOn });
}

// A blank step at `index`; none beyond the daemon's limit.
export function insertStep(steps: readonly DraftStep[], index: number): DraftStep[] {
  if (steps.length >= DRAFT_STEPS_MAX) return [...steps];
  const id = steps.reduce((last, step) => Math.max(last, step.id), -1) + 1;
  return [...steps.slice(0, index), { id, text: '' }, ...steps.slice(index)];
}

export function editStep(steps: readonly DraftStep[], index: number, text: string): DraftStep[] {
  return steps.map((step, at) => (at === index ? { ...step, text } : step));
}

export function removeStep(steps: readonly DraftStep[], index: number): DraftStep[] {
  return steps.filter((_, at) => at !== index);
}

// Swaps the step with its neighbour above (-1) or below (1).
export function moveStep(steps: readonly DraftStep[], index: number, by: -1 | 1): DraftStep[] {
  const target = index + by;
  const step = steps[index];
  const other = steps[target];
  if (step === undefined || other === undefined) return [...steps];
  return steps.map((each, at) => (at === index ? other : at === target ? step : each));
}

// The labels typed, split at commas; a label that is there already, in any case, is kept once.
export function addLabels(labels: readonly string[], typed: string): string[] {
  const next = [...labels];
  const seen = new Set(next.map((label) => label.toLowerCase()));
  for (const part of typed.split(',')) {
    const label = trimText(part);
    if (label !== '' && !seen.has(label.toLowerCase())) {
      seen.add(label.toLowerCase());
      next.push(label);
    }
  }
  return next;
}

export function removeLabel(labels: readonly string[], label: string): string[] {
  return labels.filter((each) => each !== label);
}
