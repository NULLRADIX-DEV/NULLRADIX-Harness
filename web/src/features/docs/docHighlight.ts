import { findTerm } from './docMarks';

export const HIGHLIGHT_NAME = 'docs-search';

// A common term in a long document must not make thousands of ranges.
export const MARKS_MAX = 1000;

// The CSS Custom Highlight API is missing in older browsers and in jsdom.
export function canHighlight(): boolean {
  return typeof CSS !== 'undefined' && 'highlights' in CSS && typeof Highlight !== 'undefined';
}

// A diagram or a script is not text to read.
function skipped(node: Node): boolean {
  return node.parentElement?.closest('svg, script, style') != null;
}

// A range for each place the term stands inside one text node of the rendered document.
export function termRanges(root: Node, term: string): Range[] {
  const walker = document.createTreeWalker(root, NodeFilter.SHOW_TEXT);
  const ranges: Range[] = [];
  for (let node = walker.nextNode(); node !== null; node = walker.nextNode()) {
    if (skipped(node)) continue;
    for (const [start, end] of findTerm(node.nodeValue ?? '', term)) {
      if (ranges.length >= MARKS_MAX) return ranges;
      const range = document.createRange();
      range.setStart(node, start);
      range.setEnd(node, end);
      ranges.push(range);
    }
  }
  return ranges;
}

export interface TermMarks {
  // where the document should scroll to
  first: Range | null;
  clear: () => void;
}

// Marks the term in the rendered text where the browser can, and names the first place it stands.
export function markTerm(root: Node, term: string): TermMarks {
  const ranges = termRanges(root, term);
  const registry = canHighlight() && ranges.length > 0 ? CSS.highlights : null;
  registry?.set(HIGHLIGHT_NAME, new Highlight(...ranges));
  return {
    first: ranges[0] ?? null,
    clear: () => {
      registry?.delete(HIGHLIGHT_NAME);
    },
  };
}
