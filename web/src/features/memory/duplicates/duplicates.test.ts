import { describe, expect, it } from 'vitest';
import {
  archiveCount,
  areaOf,
  canLift,
  defaultKeeper,
  generalOf,
  hasFileEntries,
  keeperCovers,
  othersOf,
} from './duplicates';
import type { DuplicateEntry } from './queries';

function entry(overrides: Partial<DuplicateEntry> = {}): DuplicateEntry {
  return {
    id: 'a',
    scope: 'project',
    projectId: 'p-1',
    projectKey: 'ARC',
    boardId: null,
    kind: 'knowledge',
    title: 'Heredoc',
    text: 'text',
    fromFile: false,
    version: 1,
    ...overrides,
  };
}

const GENERAL = entry({ id: 'g', scope: 'global', projectId: null, projectKey: null });
const ARC = entry({ id: 'a' });
const BOX = entry({ id: 'b', projectKey: 'BOX', projectId: 'p-2' });

describe('duplicate groups', () => {
  it('names the area of an entry', () => {
    expect(areaOf(GENERAL, () => 'Main')).toBe('General');
    expect(areaOf(ARC, () => 'Main')).toBe('ARC');
    expect(areaOf(entry({ scope: 'board', boardId: 'b-1' }), () => 'Main')).toBe('ARC / Main');
  });

  it('keeps the first entry unless told otherwise, and lists the others', () => {
    expect(defaultKeeper([GENERAL, ARC])).toBe('g');
    expect(defaultKeeper([])).toBe('');
    expect(othersOf([GENERAL, ARC, BOX], 'a').map((e) => e.id)).toEqual(['g', 'b']);
  });

  it('lifts only what is not in General yet', () => {
    expect(canLift([ARC, BOX])).toBe(true);
    expect(canLift([GENERAL, ARC])).toBe(true);
    expect(canLift([GENERAL, entry({ id: 'h', scope: 'global' })])).toBe(false);
  });

  it('counts what an action archives', () => {
    const all = [ARC, BOX, GENERAL];
    expect(archiveCount(all, 'a', 'merge')).toBe(2);
    // a project copy is archived too once it is lifted to a new General entry
    expect(archiveCount([ARC, BOX], 'a', 'lift')).toBe(2);
    // a General entry is reused, also when it is not the one that stays
    expect(archiveCount(all, 'g', 'lift')).toBe(2);
    expect(archiveCount(all, 'a', 'lift')).toBe(2);
  });

  it('finds the General entry a lift keeps', () => {
    expect(generalOf([ARC, GENERAL], 'a')?.id).toBe('g');
    expect(generalOf([ARC, BOX], 'a')).toBeUndefined();
  });

  it('lets a keeper merge only what it covers', () => {
    const board = entry({ id: 'x', scope: 'board', boardId: 'b-1' });
    const other = entry({ id: 'y', scope: 'board', boardId: 'b-2' });
    expect(keeperCovers(GENERAL, [ARC, BOX, board])).toBe(true);
    expect(keeperCovers(ARC, [entry({ id: 'z' }), board])).toBe(true);
    expect(keeperCovers(ARC, [BOX])).toBe(false);
    expect(keeperCovers(ARC, [GENERAL])).toBe(false);
    expect(keeperCovers(board, [entry({ id: 'w', scope: 'board', boardId: 'b-1' })])).toBe(true);
    expect(keeperCovers(board, [other])).toBe(false);
    expect(keeperCovers(board, [ARC])).toBe(false);
  });

  it('notices entries that follow a file', () => {
    expect(hasFileEntries([ARC, entry({ id: 'f', fromFile: true })])).toBe(true);
    expect(hasFileEntries([ARC, BOX])).toBe(false);
  });
});
