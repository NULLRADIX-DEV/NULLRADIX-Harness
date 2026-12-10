import type { DocSection } from './queries';

export interface LineRange {
  startLine: number;
  endLine: number;
}

// Marks that rendering removes: code ticks, emphasis, tables, escapes and link brackets.
const INLINE_MARKS = /[`*_~|\\[\]]/g;
// A heading, quote, list or number mark at the start of a line.
const LINE_MARK = /^[ \t]*(?:(?:#{1,6}|>|[-*+](?:[ \t]+\[[ xX]\])?|\d+[.)])[ \t]+)*/;
const HEADING = /^#{1,6}\s/;

// Text as the page shows it, without white space or marks, so source and selection compare.
function squash(text: string): string {
  return text.replace(/\s+/g, '').replace(INLINE_MARKS, '');
}

// The text of a source line as it renders; a link keeps its text and loses its target.
function shown(line: string): string {
  return squash(line.replace(LINE_MARK, '').replace(/\]\([^)]*\)/g, ']'));
}

// The lines of the text the way the daemon counts them: a last newline is one more empty line.
export function linesOf(content: string): string[] {
  return content.split('\n');
}

function wholeSection(sections: readonly DocSection[], index: number | null, total: number) {
  if (index === null) {
    const first = sections[0];
    return {
      startLine: 1,
      endLine: Math.max(1, first === undefined ? total : first.startLine - 1),
    };
  }
  const section = sections[index];
  return section === undefined
    ? { startLine: 1, endLine: total }
    : { startLine: section.startLine, endLine: section.endLine };
}

// The lines of the one place the selected text occurs in `region`, or null for none or several.
function occurrence(lines: readonly string[], region: LineRange, needle: string): LineRange | null {
  let plain = '';
  const owner: number[] = [];
  for (let number = region.startLine; number <= region.endLine; number += 1) {
    const text = shown(lines[number - 1] ?? '');
    plain += text;
    const from = owner.length;
    owner.length += text.length;
    owner.fill(number, from);
  }
  const first = plain.indexOf(needle);
  if (first < 0 || plain.includes(needle, first + 1)) return null;
  const startLine = owner[first];
  const endLine = owner[first + needle.length - 1];
  return startLine === undefined || endLine === undefined ? null : { startLine, endLine };
}

// The lines around the hit up to the blank lines and headings next to it.
function block(lines: readonly string[], region: LineRange, hit: LineRange): LineRange {
  const filled = (number: number) => {
    const line = lines[number - 1] ?? '';
    return line.trim() !== '' && !HEADING.test(line);
  };
  let { startLine, endLine } = hit;
  while (startLine > region.startLine && filled(startLine - 1)) startLine -= 1;
  while (endLine < region.endLine && filled(endLine + 1)) endLine += 1;
  return { startLine, endLine };
}

// The lines to edit for a selection; `sectionIndex` is the section above it, null before the first.
export function rangeOfSelection(
  content: string,
  sections: readonly DocSection[],
  sectionIndex: number | null,
  selectedText: string,
): LineRange {
  const lines = linesOf(content);
  const region = wholeSection(sections, sectionIndex, lines.length);
  const needle = squash(selectedText);
  if (needle === '') return region;
  const hit = occurrence(lines, region, needle);
  return hit === null ? region : block(lines, region, hit);
}

// The text of the lines, joined as the daemon replaces them.
export function sliceLines(content: string, range: LineRange): string {
  return linesOf(content)
    .slice(range.startLine - 1, range.endLine)
    .join('\n');
}
