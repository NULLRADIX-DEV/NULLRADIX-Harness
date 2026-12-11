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

// The lines of the text where the original lines sit now, nearest to `near`; null when gone.
export function findLines(content: string, original: string, near: number): LineRange | null {
  const lines = content.split('\n');
  const needle = original.split('\n');
  const table = prefixTable(needle);
  let best: LineRange | null = null;
  let matched = 0;
  for (const [at, line] of lines.entries()) {
    while (matched > 0 && line !== needle[matched]) matched = table[matched - 1] ?? 0;
    if (line === needle[matched]) matched += 1;
    if (matched < needle.length) continue;
    const startLine = at + 2 - needle.length;
    if (best === null || Math.abs(startLine - near) < Math.abs(best.startLine - near)) {
      best = { startLine, endLine: at + 1 };
    }
    matched = table[matched - 1] ?? 0;
  }
  return best;
}
