import type { LineRange } from '../selection';

// For each position of `needle`, how far its own start matches the text before it.
function prefixTable(needle: readonly string[]): number[] {
  const table = [0];
  let matched = 0;
  for (let at = 1; at < needle.length; at += 1) {
    while (matched > 0 && needle[at] !== needle[matched]) matched = table[matched - 1] ?? 0;
    if (needle[at] === needle[matched]) matched += 1;
    table.push(matched);
  }
  return table;
}

// Where the original lines sit in the text: none, one, or at least two places (the first two).
export function findLines(content: string, original: string): LineRange[] {
  const lines = content.split('\n');
  const needle = original.split('\n');
  const table = prefixTable(needle);
  const found: LineRange[] = [];
  let matched = 0;
  for (const [at, line] of lines.entries()) {
    while (matched > 0 && line !== needle[matched]) matched = table[matched - 1] ?? 0;
    if (line === needle[matched]) matched += 1;
    if (matched < needle.length) continue;
    found.push({ startLine: at + 2 - needle.length, endLine: at + 1 });
    if (found.length === 2) break;
    matched = table[matched - 1] ?? 0;
  }
  return found;
}
