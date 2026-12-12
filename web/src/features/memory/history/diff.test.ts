import { describe, expect, it } from 'vitest';
import { bodyDiff, fieldChanges, fold, hasChange, LCS_CELLS_MAX, type Snapshot } from './diff';

function lines(rows: ReturnType<typeof bodyDiff>): string[] {
  return rows.map(
    (row) => `${row.kind === 'same' ? ' ' : row.kind === 'added' ? '+' : '-'}${row.text}`,
  );
}

const NAMES = { project: (id: string) => `P-${id}`, board: (id: string) => `B-${id}` };

function snapshot(overrides: Partial<Snapshot> = {}): Snapshot {
  return {
    scope: 'global',
    kind: 'rule',
    state: 'active',
    title: 'Use pnpm',
    body: 'text',
    tags: [],
    always: false,
    ...overrides,
  };
}

describe('bodyDiff', () => {
  it('keeps the lines both sides share when the changes sit apart', () => {
    const rows = bodyDiff('a\nb\nc\nd\ne', 'a\nB\nc\nD\ne');
    expect(lines(rows)).toEqual([' a', '-b', '+B', ' c', '-d', '+D', ' e']);
  });

  it('finds a line that moved down as one removal and one addition', () => {
    const rows = bodyDiff('x\na\nb\nc', 'a\nb\nc\nx');
    expect(lines(rows)).toEqual(['-x', ' a', ' b', ' c', '+x']);
  });

  it('reports no change for equal texts', () => {
    expect(hasChange(bodyDiff('same\ntext', 'same\ntext'))).toBe(false);
  });

  it('shows added lines of an empty side', () => {
    expect(lines(bodyDiff('', 'one'))).toEqual(['-', '+one']);
    expect(lines(bodyDiff('a\nb', 'a\nb\nc'))).toEqual([' a', ' b', '+c']);
  });

  it('falls back to remove then add when the change is too large for the table', () => {
    const side = Math.ceil(Math.sqrt(LCS_CELLS_MAX)) + 5;
    const before = Array.from({ length: side }, (_, index) => `old ${String(index)}`);
    const after = Array.from({ length: side }, (_, index) => `new ${String(index)}`);
    const rows = bodyDiff(`start\n${before.join('\n')}\nend`, `start\n${after.join('\n')}\nend`);
    expect(rows.filter((row) => row.kind === 'removed')).toHaveLength(side);
    expect(rows.filter((row) => row.kind === 'added')).toHaveLength(side);
    expect(rows[0]).toEqual({ kind: 'same', text: 'start' });
    expect(rows[side]).toEqual({ kind: 'removed', text: `old ${String(side - 1)}` });
  });
});

describe('fold', () => {
  it('folds long runs of unchanged lines around the change', () => {
    const rows = bodyDiff(
      ['1', '2', '3', '4', '5', '6', '7', 'old', '9', '10', '11', '12', '13', '14'].join('\n'),
      ['1', '2', '3', '4', '5', '6', '7', 'new', '9', '10', '11', '12', '13', '14'].join('\n'),
    );
    const folded = fold(rows, 2);
    expect(folded[0]).toEqual({ kind: 'folded', count: 5 });
    expect(folded.at(-1)).toEqual({ kind: 'folded', count: 4 });
    expect(folded).toHaveLength(2 + 2 + 2 + 2);
  });

  it('keeps a single unchanged line instead of folding it', () => {
    const folded = fold(bodyDiff('a\nb\nold\nd\ne', 'a\nb\nnew\nd\ne'), 1);
    expect(folded[0]).toEqual({ kind: 'same', text: 'a' });
    expect(folded.some((row) => row.kind === 'folded')).toBe(false);
    expect(folded).toHaveLength(6);
  });
});

describe('fieldChanges', () => {
  it('lists only the fields that differ, as text', () => {
    const changes = fieldChanges(
      snapshot({ title: 'Old', tags: ['a', 'b'], always: false, why: 'Because' }),
      snapshot({ title: 'New', tags: [], always: true }),
      NAMES,
    );
    expect(changes.map((change) => [change.label, change.before, change.after])).toEqual([
      ['Title', 'Old', 'New'],
      ['Tags', 'a, b', 'none'],
      ['Always in prompts', 'no', 'yes'],
      ['Why', 'Because', 'none'],
    ]);
  });

  it('names the scope by project key and board name', () => {
    const changes = fieldChanges(
      snapshot({ scope: 'board', projectId: 'p1', boardId: 'b1' }),
      snapshot(),
      NAMES,
    );
    expect(changes).toEqual([
      { field: 'scope', label: 'Scope', before: 'P-p1 / B-b1', after: 'Global' },
    ]);
  });

  it('says nothing when the fields are equal, the body aside', () => {
    expect(fieldChanges(snapshot({ body: 'a' }), snapshot({ body: 'b' }), NAMES)).toEqual([]);
  });
});
