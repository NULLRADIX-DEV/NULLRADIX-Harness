import { headingLabel, plain } from './docHeadings';
import type { DocFile } from './queries';
import { rangeOfSelection, sliceLines, type LineRange } from './selection';

// Where an edit came from, in terms that survive a newer text of the document.
export interface EditTarget {
  // the section of the heading above the edit; null above the first heading
  index: number | null;
  heading: string | null;
  // which of the headings with this text it is
  turn: number;
  // the selected text for a passage; null for a whole section
  selected: string | null;
}

// The lines an editor starts from, and the hash of the text they come from.
export interface EditStart {
  range: LineRange;
  text: string;
  hash: string;
  title: string;
}

// An editor to show: the document, where it came from and the lines it starts on.
export interface Editing {
  path: string;
  start: EditStart;
  target: EditTarget;
}

type Source = Pick<DocFile, 'content' | 'sections' | 'hash'>;

export function targetOf(
  sections: Source['sections'],
  index: number | null,
  selected: string | null,
): EditTarget {
  const section = index === null ? undefined : sections[index];
  if (index === null || section === undefined) {
    return { index: null, heading: null, turn: 0, selected };
  }
  const name = plain(section.heading);
  const turn = sections.slice(0, index).filter((other) => plain(other.heading) === name).length;
  return { index, heading: section.heading, turn, selected };
}

// The editor start for the target in this text; null when its heading is not there any more.
export function startOf(source: Source, target: EditTarget): EditStart | null {
  let index: number | null = null;
  // a heading on line 1 means the text above the first heading is gone
  if (target.heading === null && source.sections[0]?.startLine === 1) return null;
  if (target.heading !== null) {
    const name = plain(target.heading);
    const same = source.sections.flatMap((section, at) =>
      plain(section.heading) === name ? [at] : [],
    );
    index = same[target.turn] ?? null;
    if (index === null) return null;
  }
  const range = rangeOfSelection(source.content, source.sections, index, target.selected ?? '');
  const label =
    target.heading === null ? 'the start of the document' : headingLabel(target.heading);
  return {
    range,
    text: sliceLines(source.content, range),
    hash: source.hash,
    title: `${target.selected === null ? 'section' : 'passage'}: ${label}`,
  };
}
