import { describe, expect, it, vi } from 'vitest';
import { DRAFT_STORAGE_PREFIX, forgetDraft, keepDraft, storedDraft } from './draftStore';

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
});
