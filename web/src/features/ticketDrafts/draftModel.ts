import type { DraftInput, DraftItem } from './queries';

// The daemon refuses a longer text; the count and the button follow the same limit.
export const TEXT_MAX = 32768;

// A draft the person works on; the id keeps its row while the list shifts.
export interface DraftRow extends DraftItem {
  id: number;
}

export function rowsOf(items: readonly DraftItem[]): DraftRow[] {
  return items.map((item, id) => ({ ...item, id }));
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

export function inputOf(row: DraftRow): DraftInput {
  return {
    title: row.title,
    description: row.description ?? '',
    acceptance: row.acceptance ?? '',
    steps: row.steps,
    labels: row.labels,
    dependsOn: row.dependsOn,
  };
}

// The first line of the criteria without its list marker.
export function firstCriterion(acceptance: string | null | undefined): string {
  const line = (acceptance ?? '').split('\n').find((text) => text.trim() !== '');
  return (line ?? '').trim().replace(/^(?:[-*+]|\d+[.)])\s+(?:\[[ xX]\]\s+)?/, '');
}

// "after #1, #3": the positions are 1-based as the rows show them.
export function afterText(dependsOn: readonly number[]): string {
  return `after ${dependsOn.map((at) => `#${String(at + 1)}`).join(', ')}`;
}

// The 0-based draft a field name such as `drafts.2.title` points at.
export function draftIndexOf(field: string): number | null {
  const found = /^drafts\.(\d+)\.[^.]+$/.exec(field);
  return found?.[1] === undefined ? null : Number(found[1]);
}
