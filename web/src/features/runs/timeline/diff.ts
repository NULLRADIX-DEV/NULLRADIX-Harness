export type DiffLineKind = 'add' | 'del' | 'ctx';

export interface DiffLine {
  kind: DiffLineKind;
  text: string;
}

export interface FileDiff {
  path: string;
  lines: DiffLine[];
  added: number;
  removed: number;
  // The call writes the whole file, so there is nothing to compare with.
  whole: boolean;
}

// Unchanged lines kept around a change.
const CONTEXT = 2;

function splitLines(text: string): string[] {
  if (text === '') return [];
  const lines = text.split('\n');
  if (lines.at(-1) === '') lines.pop();
  return lines;
}

// Lines removed, then lines added, between the text kept at both ends; the call names no more.
export function replacement(before: string, after: string): DiffLine[] {
  const old = splitLines(before);
  const next = splitLines(after);
  let head = 0;
  while (head < old.length && head < next.length && old[head] === next[head]) head += 1;
  let tail = 0;
  while (
    tail < old.length - head &&
    tail < next.length - head &&
    old[old.length - 1 - tail] === next[next.length - 1 - tail]
  ) {
    tail += 1;
  }
  if (head === old.length && head === next.length) return [];
  const lines: DiffLine[] = [];
  for (const text of old.slice(Math.max(0, head - CONTEXT), head))
    lines.push({ kind: 'ctx', text });
  for (const text of old.slice(head, old.length - tail)) lines.push({ kind: 'del', text });
  for (const text of next.slice(head, next.length - tail)) lines.push({ kind: 'add', text });
  for (const text of old.slice(old.length - tail, old.length - tail + CONTEXT)) {
    lines.push({ kind: 'ctx', text });
  }
  return lines;
}

function count(lines: readonly DiffLine[], kind: DiffLineKind): number {
  return lines.filter((line) => line.kind === kind).length;
}

function record(value: unknown): Record<string, unknown> | null {
  return value !== null && typeof value === 'object' && !Array.isArray(value)
    ? (value as Record<string, unknown>)
    : null;
}

function text(input: Record<string, unknown>, key: string): string | null {
  const value = input[key];
  return typeof value === 'string' ? value : null;
}

function fileDiff(path: string, lines: DiffLine[], whole: boolean): FileDiff {
  return { path, lines, added: count(lines, 'add'), removed: count(lines, 'del'), whole };
}

// The files a call of Edit, MultiEdit, Write or NotebookEdit changes, from its input alone.
export function fileDiffs(name: string, input: unknown): FileDiff[] {
  const fields = record(input);
  if (fields === null) return [];
  const path = text(fields, 'file_path') ?? text(fields, 'notebook_path') ?? '';
  if (name === 'Edit') {
    const before = text(fields, 'old_string');
    const after = text(fields, 'new_string');
    if (before === null || after === null) return [];
    return [fileDiff(path, replacement(before, after), false)];
  }
  if (name === 'MultiEdit') {
    const edits = Array.isArray(fields['edits']) ? (fields['edits'] as unknown[]) : [];
    const lines: DiffLine[] = [];
    for (const edit of edits) {
      const fieldsOfEdit = record(edit);
      const before = fieldsOfEdit && text(fieldsOfEdit, 'old_string');
      const after = fieldsOfEdit && text(fieldsOfEdit, 'new_string');
      if (typeof before !== 'string' || typeof after !== 'string') continue;
      for (const line of replacement(before, after)) lines.push(line);
    }
    return lines.length === 0 ? [] : [fileDiff(path, lines, false)];
  }
  if (name === 'Write') {
    const content = text(fields, 'content');
    if (content === null) return [];
    return [
      fileDiff(
        path,
        splitLines(content).map((line) => ({ kind: 'add', text: line })),
        true,
      ),
    ];
  }
  if (name === 'NotebookEdit') {
    const source = text(fields, 'new_source');
    if (source === null) return [];
    return [
      fileDiff(
        path,
        splitLines(source).map((line) => ({ kind: 'add', text: line })),
        true,
      ),
    ];
  }
  return [];
}
