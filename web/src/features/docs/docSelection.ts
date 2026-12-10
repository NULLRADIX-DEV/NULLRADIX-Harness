import { headingsMatch, markedHeadings } from './docHeadings';
import type { DocSection } from './queries';

// Where a popover for a selection goes, in window coordinates.
export interface Anchor {
  top: number;
  left: number;
}

export interface Picked {
  // the selected text with its white space collapsed
  text: string;
  // the heading above the selection by position; null above the first heading
  index: number | null;
  // whether every rendered heading is its section, so the position can be trusted
  mapped: boolean;
  anchor: Anchor;
}

// Where the browser draws the range; engines and test windows without the call give nothing.
function boxOf(range: Range): DOMRect | null {
  const measure = (range as { getBoundingClientRect?: Range['getBoundingClientRect'] })
    .getBoundingClientRect;
  return measure?.call(range) ?? null;
}

// The selection inside the rendered text of the article, or null when there is none.
export function pickSelection(
  article: HTMLElement,
  sections: readonly DocSection[],
): Picked | null {
  const body = article.querySelector('.docs-md');
  const selection = window.getSelection();
  if (body === null || selection === null || selection.rangeCount === 0 || selection.isCollapsed) {
    return null;
  }
  const range = selection.getRangeAt(0);
  if (!body.contains(range.commonAncestorContainer)) return null;
  const text = selection.toString().replace(/\s+/g, ' ').trim();
  if (text === '') return null;
  const headings = markedHeadings(article);
  // boundary points, since a selection can start on an element between its children
  const probe = document.createRange();
  let index: number | null = null;
  for (const [at, heading] of headings.entries()) {
    probe.setStartBefore(heading);
    if (range.compareBoundaryPoints(Range.START_TO_START, probe) >= 0) index = at;
  }
  const box = boxOf(range);
  const anchor =
    box === null ? { top: 80, left: 80 } : { top: box.top - 8, left: box.left + box.width / 2 };
  return { text, index, mapped: headingsMatch(headings, sections), anchor };
}
