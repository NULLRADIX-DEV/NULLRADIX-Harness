import { plain } from '../docHeadings';
import { canHighlight } from '../docHighlight';

export const COMMENT_HIGHLIGHT = 'docs-comment';
export const CURRENT_HIGHLIGHT = 'docs-comment-current';

// What a comment needs to be found again in the rendered text.
export interface Passage {
  quote: string;
  // the heading text above the passage, when the comment has one
  heading?: string | null | undefined;
}

// A diagram or a script is not text to read.
const SKIPPED = new Set(['svg', 'script', 'style']);
// Where a new block starts, so its text does not run into the text before it.
const BREAKS = new Set([
  'address',
  'article',
  'blockquote',
  'br',
  'dd',
  'details',
  'div',
  'dl',
  'dt',
  'figcaption',
  'figure',
  'h1',
  'h2',
  'h3',
  'h4',
  'h5',
  'h6',
  'hr',
  'li',
  'ol',
  'p',
  'pre',
  'section',
  'summary',
  'table',
  'td',
  'th',
  'tr',
  'ul',
]);

// The rendered text with white space collapsed, and where each character stands in the page.
export interface Flat {
  text: string;
  node: Text[];
  offset: number[];
  // the heading above the character by order; -1 above the first
  section: number[];
}

// A fake space stands for a break between blocks and maps to the character before it.
export function flatten(root: Element, headings: readonly Element[]): Flat {
  const order = new Map<Element, number>(headings.map((heading, at) => [heading, at]));
  const walker = document.createTreeWalker(root, NodeFilter.SHOW_ELEMENT | NodeFilter.SHOW_TEXT, {
    acceptNode: (node) =>
      node instanceof Element && SKIPPED.has(node.localName)
        ? NodeFilter.FILTER_REJECT
        : NodeFilter.FILTER_ACCEPT,
  });
  const chars: string[] = [];
  const flat: Flat = { text: '', node: [], offset: [], section: [] };
  let section = -1;
  let gap = false;
  for (let node = walker.nextNode(); node !== null; node = walker.nextNode()) {
    if (node instanceof Element) {
      section = order.get(node) ?? section;
      if (BREAKS.has(node.localName)) gap = true;
      continue;
    }
    if (!(node instanceof Text)) continue;
    const data = node.data;
    for (let at = 0; at < data.length; at += 1) {
      const char = data.charAt(at);
      if (/\s/.test(char)) {
        gap = true;
        continue;
      }
      const last = chars.length - 1;
      if (gap && last >= 0) {
        chars.push(' ');
        flat.node.push(flat.node[last] ?? node);
        flat.offset.push(flat.offset[last] ?? at);
        flat.section.push(section);
      }
      gap = false;
      chars.push(char);
      flat.node.push(node);
      flat.offset.push(at);
      flat.section.push(section);
    }
  }
  flat.text = chars.join('');
  return flat;
}

// The selected text as the page keeps it: one space for any run of white space.
export function collapse(text: string): string {
  return text.replace(/\s+/g, ' ').trim();
}

// The first place the quote stands, preferring the part under its heading, else the first anywhere.
export function findPassage(
  flat: Flat,
  headings: readonly Element[],
  passage: Passage,
): Range | null {
  const needle = collapse(passage.quote);
  if (needle === '') return null;
  const first = flat.text.indexOf(needle);
  if (first === -1) return null;
  const name = passage.heading == null ? '' : plain(passage.heading);
  const wanted = new Set(
    name === ''
      ? []
      : headings.flatMap((heading, at) => (plain(heading.textContent) === name ? [at] : [])),
  );
  let chosen = first;
  if (wanted.size > 0) {
    for (let at = first; at !== -1; at = flat.text.indexOf(needle, at + 1)) {
      if (wanted.has(flat.section[at] ?? -1)) {
        chosen = at;
        break;
      }
    }
  }
  const last = chosen + needle.length - 1;
  const start = flat.node[chosen];
  const end = flat.node[last];
  if (start === undefined || end === undefined) return null;
  const range = document.createRange();
  range.setStart(start, flat.offset[chosen] ?? 0);
  range.setEnd(end, (flat.offset[last] ?? 0) + 1);
  return range;
}

// The place of one passage in the rendered text, or null when it is not there any more.
export function locatePassage(
  root: Element,
  headings: readonly Element[],
  passage: Passage,
): Range | null {
  return findPassage(flatten(root, headings), headings, passage);
}

// Marks the passages where the browser can; the clear function takes the marks away again.
export function markPassages(
  root: Element,
  headings: readonly Element[],
  passages: readonly Passage[],
): () => void {
  if (!canHighlight() || passages.length === 0) return () => undefined;
  const flat = flatten(root, headings);
  const ranges: Range[] = [];
  for (const passage of passages) {
    const range = findPassage(flat, headings, passage);
    if (range !== null) ranges.push(range);
  }
  const registry = CSS.highlights;
  registry.set(COMMENT_HIGHLIGHT, new Highlight(...ranges));
  return () => {
    registry.delete(COMMENT_HIGHLIGHT);
  };
}

// Brings the passage into view and marks it as the one the person asked for.
export function showPassage(range: Range): void {
  range.startContainer.parentElement?.scrollIntoView({ block: 'center' });
  if (!canHighlight()) return;
  const current = new Highlight(range);
  // above the marks of all open comments, whatever order they were set in
  current.priority = 1;
  CSS.highlights.set(CURRENT_HIGHLIGHT, current);
}

export function clearCurrent(): void {
  if (canHighlight()) CSS.highlights.delete(CURRENT_HIGHLIGHT);
}
