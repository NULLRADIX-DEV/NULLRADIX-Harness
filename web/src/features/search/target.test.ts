import { describe, expect, it } from 'vitest';
import { BOARD_ID } from '../../test/boardServer';
import { COMMENT_ID, hit } from '../../test/searchServer';
import { openTarget } from './target';

describe('openTarget', () => {
  it('opens a ticket on its board', () => {
    expect(openTarget(hit())).toEqual({
      kind: 'go',
      to: '/board?ticket=ARC-0042',
      state: { visitBoard: BOARD_ID },
    });
  });

  it('opens a ticket found in a comment on that comment', () => {
    const target = openTarget(hit({ field: 'comment', commentId: COMMENT_ID }));
    expect(target).toMatchObject({
      kind: 'go',
      to: `/board?ticket=ARC-0042&comment=${COMMENT_ID}`,
    });
  });

  it('opens a question, also when a comment holds the words', () => {
    expect(openTarget(hit({ kind: 'question', key: 'ARC-Q0007', boardId: null }))).toEqual({
      kind: 'go',
      to: '/questions?question=ARC-Q0007',
    });
    expect(
      openTarget(
        hit({
          kind: 'question',
          key: 'ARC-Q0007',
          boardId: null,
          field: 'comment',
          commentId: 'c',
        }),
      ),
    ).toEqual({ kind: 'go', to: '/questions?question=ARC-Q0007' });
  });

  it('opens a note in the notes of its board', () => {
    expect(openTarget(hit({ kind: 'note', key: null, number: 3 }))).toEqual({
      kind: 'go',
      to: `/board?board=${BOARD_ID}&notes=1&note=3`,
    });
  });

  it('shows a run on the page', () => {
    const run = hit({ kind: 'run', status: 'failed', field: 'error' });
    expect(openTarget(run)).toEqual({ kind: 'run', runId: run.id });
  });

  it('leads nowhere when the hit lacks what it needs', () => {
    expect(openTarget(hit({ key: null }))).toBeNull();
    expect(openTarget(hit({ kind: 'note', key: null, number: null }))).toBeNull();
    expect(openTarget(hit({ kind: 'note', key: null, number: 3, boardId: null }))).toBeNull();
  });
});
