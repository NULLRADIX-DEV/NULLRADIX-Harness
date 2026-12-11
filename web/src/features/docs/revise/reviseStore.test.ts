import { describe, expect, it } from 'vitest';
import {
  REVISION_STORAGE_PREFIX,
  forgetRevision,
  keepRevision,
  storedRevision,
  type StoredRevision,
} from './reviseStore';

const BOARD = 'board-1';
const KEY = `${REVISION_STORAGE_PREFIX}${BOARD}`;

const REVISION: StoredRevision = {
  runId: 'run-1',
  path: 'docs/superpowers/specs/a.md',
  startLine: 5,
  endLine: 12,
  hash: 'h'.repeat(64),
  original: '## Goals\n\nSign in.',
  instruction: 'Shorter',
  startedAt: 1000,
};

describe('the kept revision', () => {
  it('keeps the start answer per board, so the hash and the original survive a reload', () => {
    keepRevision(BOARD, REVISION);
    expect(JSON.parse(window.localStorage.getItem(KEY) ?? 'null')).toEqual(REVISION);
    expect(storedRevision(BOARD)).toEqual(REVISION);
    expect(storedRevision('board-2')).toBeNull();
  });

  it('treats junk as nothing', () => {
    window.localStorage.setItem(KEY, '{"runId":"r"}');
    expect(storedRevision(BOARD)).toBeNull();
    window.localStorage.setItem(KEY, 'no json');
    expect(storedRevision(BOARD)).toBeNull();
    window.localStorage.setItem(KEY, JSON.stringify({ ...REVISION, startLine: 0 }));
    expect(storedRevision(BOARD)).toBeNull();
  });

  it('forgets only the run it is asked about', () => {
    keepRevision(BOARD, REVISION);
    forgetRevision(BOARD, 'run-2');
    expect(storedRevision(BOARD)).toEqual(REVISION);
    forgetRevision(BOARD, 'run-1');
    expect(window.localStorage.getItem(KEY)).toBeNull();
  });
});
