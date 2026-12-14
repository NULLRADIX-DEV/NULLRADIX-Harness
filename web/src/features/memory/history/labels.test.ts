import { describe, expect, it } from 'vitest';
import { actorLabel, changeLabel } from './labels';

describe('changeLabel', () => {
  it('tells a restore from the archive apart from a restore of an older version', () => {
    expect(changeLabel('restore')).toBe('Brought back from archive');
    expect(changeLabel('rollback')).toBe('Restored an older version');
  });
});

describe('actorLabel', () => {
  it('names the code map as the writer of the review dates of moved code', () => {
    expect(actorLabel({ kind: 'agent', id: 'code-map' })).toBe('Code map');
    expect(actorLabel({ kind: 'agent', id: 'run:1' })).toBe('Agent (run:1)');
  });
});
