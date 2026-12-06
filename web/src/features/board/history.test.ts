import { describe, expect, it } from 'vitest';
import type { HistoryLine } from '../tickets/queries';
import { historyView } from './history';

function line(field: string, from: string | null, to: string | null, note?: string): HistoryLine {
  return {
    at: 1,
    actorId: 'a',
    actorName: 'Ben',
    field,
    from,
    to,
    ...(note === undefined ? {} : { note }),
  };
}

const ARROW = String.fromCharCode(0x2192);
const NONE = String.fromCharCode(0x2013);

describe('historyView', () => {
  it('shows status changes with labels and marks done', () => {
    expect(historyView(line('status', null, 'backlog', 'created'))).toMatchObject({
      title: 'Created in Backlog',
      meta: ['Ben', 'created'],
    });
    expect(historyView(line('status', 'in-progress', 'done'))).toMatchObject({
      title: `In progress ${ARROW} Done`,
      tone: 'ok',
      highlight: true,
    });
  });

  it('shows a block with its reason', () => {
    expect(historyView(line('blockedReason', null, 'API missing'))).toMatchObject({
      title: 'Blocked',
      error: 'API missing',
      tone: 'error',
    });
  });

  it('shows long texts by what happened and lists as text', () => {
    expect(historyView(line('description', '0 characters', '12 characters')).title).toBe(
      'Description written',
    );
    expect(historyView(line('plan', '40 characters', '0 characters')).title).toBe('Plan cleared');
    expect(historyView(line('labels', '["web"]', '["web","ui"]'))).toMatchObject({
      title: 'Labels: web, ui',
      meta: ['Ben', 'before: web'],
    });
  });

  it('shows the areas as lists and the spec as a changed field', () => {
    expect(historyView(line('touches', '[]', '["src/a","docs"]'))).toMatchObject({
      title: 'Touches: src/a, docs',
      meta: ['Ben', `before: ${NONE}`],
    });
    expect(historyView(line('produces', '["a"]', '[]')).title).toBe(`Produces: ${NONE}`);
    expect(historyView(line('specTask', null, 'T012')).title).toBe(
      `Spec task: ${NONE} ${ARROW} T012`,
    );
  });

  it('shows steps with the note only when it adds something', () => {
    expect(historyView(line('step', '2: open', '2: done', 'Write the page'))).toMatchObject({
      title: 'Step 2: done',
      meta: ['Ben', 'Write the page'],
    });
    expect(historyView(line('step', null, '3: Test', 'step added')).meta).toEqual([
      'Ben',
      'step added',
    ]);
  });

  it('shows question changes with the state labels and the key from the note', () => {
    const view = historyView(
      line('question', 'open', 'answered', 'plan: ARC-Q0007 "Which db?"; reason: settled'),
    );
    expect(view).toMatchObject({
      title: `Question Open ${ARROW} Answered`,
      questionKey: 'ARC-Q0007',
      meta: ['Ben', 'plan: ARC-Q0007 "Which db?"; reason: settled'],
    });
    expect(historyView(line('question', null, 'open', 'plan: A2-Q12 "x"'))).toMatchObject({
      title: `Question ${NONE} ${ARROW} Open`,
      questionKey: 'A2-Q12',
    });
  });

  it('gives no question key when the note has none', () => {
    expect(historyView(line('question', 'open', 'discarded'))).not.toHaveProperty('questionKey');
    expect(historyView(line('question', 'open', 'discarded', 'see ARC-0007'))).not.toHaveProperty(
      'questionKey',
    );
  });

  it('shows the branch and the worktree, or that they were removed', () => {
    expect(historyView(line('branch', null, 'work/arc-1')).title).toBe('Branch work/arc-1');
    expect(historyView(line('branch', 'work/arc-1', null)).title).toBe('Branch removed');
    expect(historyView(line('worktree', null, 'C:/wt/arc-1')).title).toBe('Worktree C:/wt/arc-1');
    expect(historyView(line('worktree', 'C:/wt/arc-1', null)).title).toBe('Worktree removed');
  });

  it('shows the wait for a review apart from a block', () => {
    expect(
      historyView(line('blockedReason', null, 'Human Interaction: review before merge')),
    ).toMatchObject({
      tone: 'warn',
      title: 'Waiting for review',
      detail: 'Human Interaction: review before merge',
      highlight: true,
    });
    expect(historyView(line('blockedReason', null, 'Human Interaction: other'))).toMatchObject({
      tone: 'error',
      title: 'Blocked',
    });
  });

  it('falls back to the field name and both values', () => {
    expect(historyView(line('targetBranch', null, 'main')).title).toBe(
      `Target branch: ${String.fromCharCode(0x2013)} ${ARROW} main`,
    );
  });
});
