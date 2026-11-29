// A task line: quote marks, a bullet or number, the box and some text, as marked reads them.
const TASK = /^(?:[ \t]*>[ \t]?)*[ \t]*(?:[-*+]|\d{1,9}[.)])[ \t]+\[([ xX])\][ \t]+\S/;
const FENCE = /^ {0,3}(`{3,}|~{3,})/;

// Offset of the mark inside every task box, in document order; fenced code has none.
export function taskMarks(source: string): number[] {
  const marks: number[] = [];
  let fence: string | null = null;
  let offset = 0;
  for (const line of source.split('\n')) {
    const opener = FENCE.exec(line)?.[1];
    if (fence !== null) {
      if (
        opener !== undefined &&
        opener.startsWith(fence.charAt(0)) &&
        opener.length >= fence.length
      ) {
        fence = null;
      }
    } else if (opener !== undefined) {
      fence = opener;
    } else {
      const task = TASK.exec(line);
      if (task) marks.push(offset + task[0].lastIndexOf('[') + 1);
    }
    offset += line.length + 1;
  }
  return marks;
}

// The source with task `index` ticked or cleared; null when there is no such task.
export function toggleTask(source: string, index: number): string | null {
  const mark = taskMarks(source)[index];
  if (mark === undefined) return null;
  const next = source[mark] === ' ' ? 'x' : ' ';
  return source.slice(0, mark) + next + source.slice(mark + 1);
}
