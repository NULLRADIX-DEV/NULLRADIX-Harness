import {
  BOARD_PARAM,
  COMMENT_PARAM,
  NOTES_PARAM,
  NOTE_PARAM,
  TICKET_PARAM,
  type BoardVisit,
} from '../board/BoardPage';
import { QUESTION_PARAM } from '../questions/params';
import type { SearchHit } from './queries';

// Where a hit leads: an address of the app, or a run the page shows itself.
export type OpenTarget =
  { kind: 'go'; to: string; state?: BoardVisit } | { kind: 'run'; runId: string };

// What names a hit: the key of a ticket or question, the number of a note.
export function hitName(hit: SearchHit): string {
  if (hit.kind === 'note')
    return hit.number === null || hit.number === undefined ? '' : `#${String(hit.number)}`;
  return hit.key ?? '';
}

// A ticket opens on its board, a comment hit on that comment; questions and notes open as links do.
export function openTarget(hit: SearchHit): OpenTarget | null {
  if (hit.kind === 'run') return { kind: 'run', runId: hit.id };
  if (hit.kind === 'question') {
    if (!hit.key) return null;
    return { kind: 'go', to: `/questions?${QUESTION_PARAM}=${encodeURIComponent(hit.key)}` };
  }
  if (hit.kind === 'note') {
    if (!hit.boardId || hit.number === null || hit.number === undefined) return null;
    const query = new URLSearchParams({
      [BOARD_PARAM]: hit.boardId,
      [NOTES_PARAM]: '1',
      [NOTE_PARAM]: String(hit.number),
    });
    return { kind: 'go', to: `/board?${query.toString()}` };
  }
  if (!hit.key) return null;
  const query = new URLSearchParams({ [TICKET_PARAM]: hit.key });
  if (hit.field === 'comment' && hit.commentId) query.set(COMMENT_PARAM, hit.commentId);
  const visit: BoardVisit | null = hit.boardId ? { visitBoard: hit.boardId } : null;
  return {
    kind: 'go',
    to: `/board?${query.toString()}`,
    ...(visit === null ? {} : { state: visit }),
  };
}
