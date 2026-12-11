import { describe, expect, it, vi } from 'vitest';
import {
  DRAFT_STORAGE_PREFIX,
  forgetDraft,
  isShown,
  keepDraft,
  showRun,
  storedDraft,
  storedRun,
} from './draftStore';

describe('draftStore', () => {
  it('keeps the run of a board under its own key and forgets it', () => {
    expect(storedDraft('board-1')).toBeNull();
    keepDraft('board-1', 'run-1');
    expect(window.localStorage.getItem(`${DRAFT_STORAGE_PREFIX}board-1`)).toBe('run-1');
    expect(storedDraft('board-1')).toBe('run-1');
    expect(storedDraft('board-2')).toBeNull();
    forgetDraft('board-1', 'run-1');
    expect(window.localStorage.getItem(`${DRAFT_STORAGE_PREFIX}board-1`)).toBeNull();
    expect(storedDraft('board-1')).toBeNull();
  });

  it('keeps a newer run another tab stored when an older one is forgotten', () => {
    keepDraft('board-5', 'run-new');
    forgetDraft('board-5', 'run-old');
    expect(storedDraft('board-5')).toBe('run-new');
    forgetDraft('board-5', 'run-new');
    expect(storedDraft('board-5')).toBeNull();
  });

  it('reads a blank value as nothing', () => {
    window.localStorage.setItem(`${DRAFT_STORAGE_PREFIX}board-3`, '  ');
    expect(storedDraft('board-3')).toBeNull();
  });

  it('keeps the run for the visit while the storage refuses it', () => {
    const blocked = vi.spyOn(Storage.prototype, 'setItem').mockImplementation(() => {
      throw new Error('blocked');
    });
    try {
      keepDraft('board-4', 'run-4');
    } finally {
      blocked.mockRestore();
    }
    expect(storedDraft('board-4')).toBe('run-4');
    forgetDraft('board-4', 'run-4');
    expect(storedDraft('board-4')).toBeNull();
  });

  it('keeps the document of a run next to its id', () => {
    const document = { path: 'docs/a.md', title: 'A' };
    keepDraft('board-6', 'run-6', document);
    expect(storedRun('board-6')).toEqual({ runId: 'run-6', document });
    expect(storedDraft('board-6')).toBe('run-6');
    forgetDraft('board-6', 'run-6');
    expect(storedRun('board-6')).toBeNull();
  });

  it('reads a bare id as a run without a document and junk as nothing', () => {
    window.localStorage.setItem(`${DRAFT_STORAGE_PREFIX}board-7`, 'run-7');
    expect(storedRun('board-7')).toEqual({ runId: 'run-7', document: null });
    window.localStorage.setItem(`${DRAFT_STORAGE_PREFIX}board-8`, '{"runId":5}');
    expect(storedRun('board-8')).toBeNull();
    window.localStorage.setItem(`${DRAFT_STORAGE_PREFIX}board-9`, '{not json');
    expect(storedRun('board-9')).toBeNull();
    window.localStorage.setItem(
      `${DRAFT_STORAGE_PREFIX}board-10`,
      '{"runId":"run-10","document":{"path":4}}',
    );
    expect(storedRun('board-10')).toEqual({ runId: 'run-10', document: null });
  });

  it('counts the dialogs that show a run', () => {
    const first = showRun('run-11');
    const second = showRun('run-11');
    first();
    expect(isShown('run-11')).toBe(true);
    second();
    expect(isShown('run-11')).toBe(false);
  });
});
