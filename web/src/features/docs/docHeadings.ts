import type { DocSection } from './queries';

const HEADINGS = 'h1, h2, h3, h4, h5, h6';

// Gives every rendered heading its position, so it can be matched to the sections of the server.
export function markHeadings(root: HTMLElement): void {
  for (const [index, heading] of root.querySelectorAll<HTMLElement>(HEADINGS).entries()) {
    heading.dataset['section'] = String(index);
  }
}

// The marked headings in order.
export function markedHeadings(root: HTMLElement): HTMLElement[] {
  return Array.from(root.querySelectorAll<HTMLElement>('[data-section]'));
}

// The heading as the list of contents shows it, without emphasis or code marks.
export function headingLabel(text: string): string {
  return text.replace(/[*`]/g, '').trim();
}

// The text of a heading for matching: no marks, one space between words.
export function plain(text: string): string {
  return text
    .replace(/[*_`~]/g, '')
    .replace(/\s+/g, ' ')
    .trim();
}

// The heading of a section: by position when the counts agree, else the same text in the same turn.
export function headingFor(
  headings: readonly HTMLElement[],
  sections: readonly DocSection[],
  index: number,
): HTMLElement | null {
  if (headings.length === sections.length) return headings[index] ?? null;
  const section = sections[index];
  if (section === undefined) return null;
  const text = plain(section.heading);
  const turn = sections.slice(0, index).filter((other) => plain(other.heading) === text).length;
  return headings.filter((heading) => plain(heading.textContent) === text)[turn] ?? null;
}

// Letters and digits only; a link keeps its text and loses its target.
function key(text: string): string {
  return text.replace(/\]\([^)]*\)/g, ']').replace(/[^\p{L}\p{N}]/gu, '');
}

// Whether every rendered heading is the one of the section at its position.
export function headingsMatch(
  headings: readonly HTMLElement[],
  sections: readonly DocSection[],
): boolean {
  return (
    headings.length === sections.length &&
    headings.every((heading, at) => key(heading.textContent) === key(sections[at]?.heading ?? ''))
  );
}
