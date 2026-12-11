import type { DraftInput, DraftItem, DraftSource } from './queries';

// The daemon refuses a longer text; the count and the button follow the same limit.
export const TEXT_MAX = 32768;

// The limits of the confirmed drafts, in UTF-16 units as the daemon counts them.
export const DRAFTS_MAX = 15;
export const DRAFT_STEPS_MAX = 30;
export const TITLE_MAX = 400;
export const STEP_MAX = 1000;
export const LABEL_MAX = 100;

// The characters Rust's `trim` removes; `String.trim` differs at U+0085 and U+FEFF.
const SPACE_CODES = new Set([
  0x09, 0x0a, 0x0b, 0x0c, 0x0d, 0x20, 0x85, 0xa0, 0x1680, 0x2028, 0x2029, 0x202f, 0x205f, 0x3000,
]);

function isSpace(code: number): boolean {
  return SPACE_CODES.has(code) || (code >= 0x2000 && code <= 0x200a);
}

// Trims as the daemon does, in one pass.
export function trimText(text: string): string {
  let start = 0;
  let end = text.length;
  while (start < end && isSpace(text.charCodeAt(start))) start += 1;
  while (end > start && isSpace(text.charCodeAt(end - 1))) end -= 1;
  return text.slice(start, end);
}

export interface DraftStep {
  id: number;
  text: string;
}

// A draft the person works on; the ids keep its row and steps while the lists change.
export interface DraftRow {
  id: number;
  title: string;
  description: string;
  acceptance: string;
  steps: DraftStep[];
  labels: string[];
  dependsOn: number[];
  // where in the document the draft comes from; none for a text
  source?: DraftSource;
}

export function rowsOf(items: readonly DraftItem[]): DraftRow[] {
  return items.map((item, id) => ({
    id,
    title: item.title,
    description: item.description ?? '',
    acceptance: item.acceptance ?? '',
    steps: item.steps.map((text, at) => ({ id: at, text })),
    labels: [...item.labels],
    dependsOn: [...item.dependsOn],
    ...(item.source == null ? {} : { source: item.source }),
  }));
}

export function emptyRow(id: number): DraftRow {
  return { id, title: '', description: '', acceptance: '', steps: [], labels: [], dependsOn: [] };
}

// What the daemon is sent: trimmed title and steps, and no blank step.
export function inputOf(row: DraftRow): DraftInput {
  return {
    title: trimText(row.title),
    description: row.description,
    acceptance: row.acceptance,
    steps: row.steps.map((step) => trimText(step.text)).filter((text) => text !== ''),
    labels: row.labels,
    dependsOn: row.dependsOn,
    ...(row.source === undefined ? {} : { source: row.source }),
  };
}

// "Lines 4-9", or "Line 4" when the place is one line.
export function linesText(source: DraftSource): string {
  return source.startLine === source.endLine
    ? `Line ${String(source.startLine)}`
    : `Lines ${String(source.startLine)}-${String(source.endLine)}`;
}

// Whether the drafts differ from what the model wrote.
export function isEdited(rows: readonly DraftRow[], items: readonly DraftItem[]): boolean {
  const sent = (list: readonly DraftRow[]) => JSON.stringify(list.map(inputOf));
  return sent(rows) !== sent(rowsOf(items));
}

export function hasTitle(row: DraftRow): boolean {
  return trimText(row.title) !== '';
}

// The drafts the daemon takes: 1 to 15, each with a title.
export function canCreate(rows: readonly DraftRow[]): boolean {
  return rows.length >= 1 && rows.length <= DRAFTS_MAX && rows.every(hasTitle);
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

// The 0-based draft and the field a name such as `drafts.2.title` points at.
export function draftFieldOf(field: string): { index: number; name: string } | null {
  const found = /^drafts\.(\d+)\.([^.]+)$/.exec(field);
  const [, index, name] = found ?? [];
  return index === undefined || name === undefined ? null : { index: Number(index), name };
}
