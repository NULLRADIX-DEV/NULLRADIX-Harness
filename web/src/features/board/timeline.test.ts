import { describe, expect, it } from 'vitest';
import { dispatchRun } from '../../test/runFixtures';
import type { Comment, HistoryLine } from '../tickets/queries';
import { NO_BRANCH_REASON, type BranchCommit, type BranchCommits } from './commitQueries';
import {
  TIMELINE_KINDS,
  buildTimeline,
  byDay,
  commitsNote,
  countKinds,
  dayLabel,
  fieldKind,
  isLongText,
  markerKind,
  type TimelineKind,
} from './timeline';

const ARROW = String.fromCharCode(0x2192);

function line(at: number, field: string, to: string | null, from: string | null = null) {
  return { at, actorId: 'a', actorName: 'Ben', field, from, to } satisfies HistoryLine;
}

function comment(at: number, body: string, overrides: Partial<Comment> = {}): Comment {
  return {
    id: `c${String(at)}`,
    ticketKey: 'ARC-0001',
    authorId: 'a',
    authorName: 'Ben',
    authorKind: 'human',
    body,
    createdAt: at,
    ...overrides,
  };
}

describe('fieldKind', () => {
  it.each<[string, TimelineKind]>([
    ['status', 'status'],
    ['blockedReason', 'status'],
    ['assignee', 'claim'],
    ['planningClaimBy', 'claim'],
    ['question', 'question'],
    ['branch', 'git'],
    ['worktree', 'git'],
    ['targetBranch', 'git'],
    ['title', 'content'],
    ['description', 'content'],
    ['plan', 'content'],
    ['handbook', 'content'],
    ['diagram', 'content'],
    ['acceptance', 'content'],
    ['step', 'content'],
    ['priority', 'other'],
    ['labels', 'other'],
    ['dependsOn', 'other'],
    ['needsPlanning', 'other'],
    ['boardId', 'other'],
    ['plannedBy', 'other'],
    ['spec', 'other'],
    ['specTask', 'other'],
    ['touches', 'other'],
    ['consumes', 'other'],
    ['produces', 'other'],
    ['somethingNew', 'other'],
  ])('puts %s under %s', (field, kind) => {
    expect(fieldKind(field)).toBe(kind);
  });
});

describe('markerKind', () => {
  it.each<[string | null | undefined, TimelineKind]>([
    ['merged', 'git'],
    ['merge-conflict', 'git'],
    ['merge-wait', 'git'],
    ['merge', 'git'],
    ['start', 'run'],
    ['abort', 'run'],
    ['pause', 'run'],
    ['question', 'run'],
    ['setup', 'run'],
    ['research-empty', 'run'],
    ['plan-empty', 'run'],
    ['review', 'run'],
    ['review-returned', 'run'],
    [null, 'comment'],
    [undefined, 'comment'],
    ['from-a-newer-daemon', 'comment'],
    ['constructor', 'comment'],
  ])('puts the marker %s under %s', (marker, kind) => {
    expect(markerKind(marker)).toBe(kind);
  });
});

describe('buildTimeline', () => {
  it('merges history, comments and runs oldest first', () => {
    const events = buildTimeline(
      [line(30, 'status', 'done', 'backlog'), line(10, 'status', 'backlog')],
      [comment(20, 'Looks fine')],
      [dispatchRun({ id: 'r1', startedAt: 15, finishedAt: 25 })],
    );
    expect(events.map((event) => event.key)).toEqual([
      'h-1',
      'r-r1-start',
      'c-c20',
      'r-r1-end',
      'h-0',
    ]);
    expect(events.map((event) => event.at)).toEqual([10, 15, 20, 25, 30]);
  });

  it('keeps history, then comments, then runs for the same time', () => {
    const events = buildTimeline(
      [line(5, 'status', 'backlog'), line(5, 'priority', 'high')],
      [comment(5, 'one'), comment(5, 'two', { id: 'second' })],
      [dispatchRun({ id: 'r1', startedAt: 5, finishedAt: 5 })],
    );
    expect(events.map((event) => event.key)).toEqual([
      'h-0',
      'h-1',
      'c-c5',
      'c-second',
      'r-r1-start',
      'r-r1-end',
    ]);
  });

  it('gives every event its own key', () => {
    const events = buildTimeline(
      [line(1, 'status', 'a'), line(1, 'status', 'a')],
      [comment(1, 'x')],
      [dispatchRun({ id: 'r1', startedAt: 1, finishedAt: 1 })],
    );
    expect(new Set(events.map((event) => event.key)).size).toBe(events.length);
  });

  it('classifies each source', () => {
    const events = buildTimeline(
      [line(1, 'branch', 'work/x')],
      [comment(2, 'hello'), comment(3, 'merged it', { systemMarker: 'merged' })],
      [dispatchRun({ startedAt: 4, finishedAt: null, status: 'running' })],
    );
    expect(events.map((event) => event.kind)).toEqual(['git', 'comment', 'git', 'run']);
  });

  it('shows a plain comment with its author and the text as Markdown', () => {
    const [person, agent] = buildTimeline(
      [],
      [comment(1, '**hi**'), comment(2, 'done', { authorName: 'claude', authorKind: 'session' })],
      [],
    );
    expect(person?.view).toEqual({
      tone: 'info',
      title: 'Ben',
      meta: ['person'],
      highlight: true,
      markdown: '**hi**',
    });
    expect(agent?.view).toMatchObject({ tone: 'plain', title: 'claude', meta: ['agent'] });
  });

  it.each([
    ['start', 'Run started', 'info', 'detail'],
    ['abort', 'Run aborted', 'error', 'error'],
    ['pause', 'Dispatcher paused', 'warn', 'detail'],
    ['question', 'Waiting on a question', 'warn', 'detail'],
    ['setup', 'Worktree setup failed', 'error', 'error'],
    ['review', 'Waiting for review before the merge', 'warn', 'detail'],
    ['review-returned', 'Returned to the agent', 'info', 'detail'],
    ['research-empty', 'Research found nothing', 'plain', 'detail'],
    ['plan-empty', 'Plan came back empty', 'plain', 'detail'],
    ['merged', 'Merged', 'ok', 'detail'],
    ['merge-conflict', 'Merge conflict', 'error', 'error'],
    ['merge-wait', 'Merge waits', 'warn', 'detail'],
    ['merge', 'Merge', 'plain', 'detail'],
  ] as const)('shows the marker %s as %s', (systemMarker, title, tone, box) => {
    const [event] = buildTimeline(
      [],
      [
        comment(1, 'the reason', {
          systemMarker,
          authorName: 'dispatcher',
          authorKind: 'dispatcher',
        }),
      ],
      [],
    );
    expect(event?.view).toMatchObject({ title, tone, meta: ['dispatcher'], [box]: 'the reason' });
    expect(event?.view).not.toHaveProperty('markdown');
    expect(event?.view).not.toHaveProperty(box === 'error' ? 'detail' : 'error');
  });

  it('leaves out the box of a marker comment without a text', () => {
    const [event] = buildTimeline([], [comment(1, '  ', { systemMarker: 'abort' })], []);
    expect(event?.view).not.toHaveProperty('error');
    expect(event?.view).not.toHaveProperty('detail');
  });

  it('shows a marker it does not know as a plain comment', () => {
    const unknown = { systemMarker: 'from-a-newer-daemon' } as unknown as Partial<Comment>;
    const [event] = buildTimeline([], [comment(1, 'text', unknown)], []);
    expect(event).toMatchObject({ kind: 'comment', view: { title: 'Ben', markdown: 'text' } });
  });

  it('shows a run start and a successful end', () => {
    const events = buildTimeline(
      [],
      [],
      [
        dispatchRun({
          id: 'r1',
          label: 'ARC-0001 work',
          startedAt: 10,
          finishedAt: 20,
          exitCode: 0,
        }),
      ],
    );
    expect(events[0]).toMatchObject({
      key: 'r-r1-start',
      at: 10,
      kind: 'run',
      view: { tone: 'info', title: 'ARC-0001 work started' },
    });
    expect(events[1]).toMatchObject({
      key: 'r-r1-end',
      at: 20,
      view: { tone: 'ok', title: 'ARC-0001 work finished', meta: ['exit 0'] },
    });
    expect(events[1]?.view).not.toHaveProperty('error');
  });

  it.each([
    ['failed', 'failed'],
    ['cancelled', 'cancelled'],
    ['timed-out', 'timed out'],
    ['lost', 'lost'],
  ] as const)('ends a %s run with an error', (status, words) => {
    const events = buildTimeline(
      [],
      [],
      [dispatchRun({ label: 'Merge', status, startedAt: 10, finishedAt: 20, error: 'it broke' })],
    );
    expect(events[1]?.view).toMatchObject({
      tone: 'error',
      title: `Merge ${words}`,
      error: 'it broke',
    });
  });

  it.each(['starting', 'running'] as const)('gives a %s run no end event', (status) => {
    const events = buildTimeline([], [], [dispatchRun({ status, startedAt: 10, finishedAt: 20 })]);
    expect(events.map((event) => event.key.slice(-5))).toEqual(['start']);
  });

  it('gives a run without a start time no start event', () => {
    const events = buildTimeline(
      [],
      [],
      [dispatchRun({ id: 'r1', startedAt: null, finishedAt: 20 })],
    );
    expect(events.map((event) => event.key)).toEqual(['r-r1-end']);
  });

  it('gives a run without times no events', () => {
    expect(
      buildTimeline([], [], [dispatchRun({ startedAt: null, finishedAt: null, status: 'lost' })]),
    ).toEqual([]);
  });

  it('shows the history views of lines that link a question', () => {
    const [event] = buildTimeline(
      [{ ...line(1, 'question', 'answered', 'open'), note: 'plan: ARC-Q0001 "Which db?"' }],
      [],
      [],
    );
    expect(event).toMatchObject({
      kind: 'question',
      view: { title: `Question Open ${ARROW} Answered`, questionKey: 'ARC-Q0001' },
    });
  });
});

const HASH = '0123456789abcdef0123456789abcdef01234567';

function commit(at: number, overrides: Partial<BranchCommit> = {}): BranchCommit {
  return { hash: HASH, author: 'Ann', at, subject: 'Fix the login', ...overrides };
}

describe('commits in the timeline', () => {
  it('shows a commit under Git with its short id and author', () => {
    const [event] = buildTimeline([], [], [], [commit(7)]);
    expect(event).toEqual({
      key: `g-${HASH}`,
      at: 7,
      kind: 'git',
      view: {
        tone: 'plain',
        title: 'Fix the login',
        meta: ['Commit 012345678', 'Ann'],
        highlight: false,
      },
    });
  });

  it('puts commits among the other events by time and after them on the same time', () => {
    const events = buildTimeline(
      [line(5, 'status', 'backlog'), line(30, 'status', 'done', 'backlog')],
      [comment(5, 'one')],
      [dispatchRun({ id: 'r1', startedAt: 5, finishedAt: null, status: 'running' })],
      [commit(5), commit(10, { hash: 'abcdef012345' })],
    );
    expect(events.map((event) => event.key)).toEqual([
      'h-0',
      'c-c5',
      'r-r1-start',
      `g-${HASH}`,
      'g-abcdef012345',
      'h-1',
    ]);
  });

  it('keeps the timeline without commits as it was', () => {
    expect(buildTimeline([line(1, 'status', 'a')], [], [])).toEqual(
      buildTimeline([line(1, 'status', 'a')], [], [], []),
    );
  });
});

describe('commitsNote', () => {
  const unreadable = (status: 'unavailable' | 'failed', reason?: string): BranchCommits => ({
    status,
    commits: [],
    ...(reason === undefined ? {} : { reason }),
  });

  it('says nothing while the commits are not loaded or were read', () => {
    expect(commitsNote(undefined, false)).toBeUndefined();
    expect(commitsNote({ status: 'ok', commits: [] }, false)).toBeUndefined();
  });

  it.each(['unavailable', 'failed'] as const)(
    'says why a %s read cannot show commits',
    (status) => {
      expect(commitsNote(unreadable(status, 'the branch is gone'), false)).toBe(
        'Commits cannot be read: the branch is gone',
      );
    },
  );

  it('says nothing for a ticket that never had a branch', () => {
    expect(commitsNote(unreadable('unavailable', NO_BRANCH_REASON), false)).toBeUndefined();
  });

  it('still tells a failure that carries the words of a ticket without a branch', () => {
    expect(commitsNote(unreadable('failed', NO_BRANCH_REASON), false)).toBe(
      `Commits cannot be read: ${NO_BRANCH_REASON}`,
    );
  });

  it('names a missing reason and a failed request', () => {
    expect(commitsNote(unreadable('failed'), false)).toBe(
      'Commits cannot be read: no reason was given',
    );
    expect(commitsNote(undefined, true)).toBe('Commits cannot be read: the request failed');
  });
});

describe('countKinds', () => {
  it('counts the events of each kind', () => {
    const events = buildTimeline(
      [line(1, 'status', 'backlog'), line(2, 'status', 'done'), line(3, 'priority', 'high')],
      [comment(4, 'x')],
      [],
    );
    expect(Object.fromEntries(countKinds(events))).toEqual({ status: 2, other: 1, comment: 1 });
  });

  it('lists the kinds in the order of the chips', () => {
    expect(TIMELINE_KINDS).toEqual([
      'status',
      'claim',
      'run',
      'question',
      'git',
      'comment',
      'content',
      'other',
    ]);
  });
});

describe('isLongText', () => {
  it('folds above 600 characters or 8 lines', () => {
    expect(isLongText('x'.repeat(600))).toBe(false);
    expect(isLongText('x'.repeat(601))).toBe(true);
    expect(isLongText('a\n'.repeat(7) + 'a')).toBe(false);
    expect(isLongText('a\n'.repeat(8) + 'a')).toBe(true);
  });
});

describe('days', () => {
  const NOW = new Date(2026, 5, 15, 12).getTime();

  it('names today, yesterday and older days', () => {
    expect(dayLabel(new Date(2026, 5, 15, 1).getTime(), NOW)).toBe('Today');
    expect(dayLabel(new Date(2026, 5, 14, 23).getTime(), NOW)).toBe('Yesterday');
    expect(dayLabel(new Date(2026, 4, 2).getTime(), NOW)).not.toMatch(/2026/);
    expect(dayLabel(new Date(2025, 4, 2).getTime(), NOW)).toMatch(/2025/);
  });

  it('groups neighbours of the same day in the order given', () => {
    const items = [
      { at: new Date(2026, 5, 15, 9).getTime() },
      { at: new Date(2026, 5, 15, 8).getTime() },
      { at: new Date(2026, 5, 14, 9).getTime() },
      { at: new Date(2026, 5, 15, 7).getTime() },
    ];
    expect(byDay(items, NOW).map((day) => [day.label, day.items.length])).toEqual([
      ['Today', 2],
      ['Yesterday', 1],
      ['Today', 1],
    ]);
  });
});
