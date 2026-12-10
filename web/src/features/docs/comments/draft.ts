import { useState } from 'react';
import { plain } from '../docHeadings';
import type { Picked } from '../docSelection';
import type { DocFile } from '../queries';
import { rangeOfSelection } from '../selection';

// The passage a comment is about and where it stands in the document.
export interface CommentTarget {
  quote: string;
  heading: string | null;
  lines: { startLine: number; endLine: number } | null;
}

// A comment being written, on the open document of a board.
export interface CommentDraft extends CommentTarget {
  boardId: string;
  path: string;
}

// The target of a selection; heading and lines only when the headings match the sections.
export function commentTarget(
  data: Pick<DocFile, 'content' | 'sections'>,
  picked: Pick<Picked, 'text' | 'index' | 'mapped'>,
): CommentTarget {
  if (!picked.mapped) return { quote: picked.text, heading: null, lines: null };
  const section = picked.index === null ? undefined : data.sections[picked.index];
  return {
    quote: picked.text,
    heading: section === undefined ? null : plain(section.heading),
    lines: rangeOfSelection(data.content, data.sections, picked.index, picked.text),
  };
}

// The draft of the open document; one for another document or board is dropped.
export function useCommentDraft(boardId: string, path: string | null) {
  const [state, setState] = useState<CommentDraft | null>(null);
  const draft = state?.boardId === boardId && state.path === path ? state : null;
  if (state !== null && draft === null) setState(null);
  return [draft, setState] as const;
}
