import { describe, expect, it } from 'vitest';
import { liveRegistry } from '../../app/liveRegistry';
import { commitKeys, commitsLive } from './commitQueries';

function covers(prefix: readonly unknown[], key: readonly unknown[]): boolean {
  return prefix.every((part, index) => key[index] === part);
}

describe('commit keys', () => {
  it('are reloaded by changes of the ticket, its worktree and its runs', () => {
    const key = commitKeys.of('ARC-1');
    for (const entity of ['ticket', 'worktree', 'run']) {
      const prefixes = liveRegistry[entity] ?? [];
      expect(
        prefixes.some((prefix) => covers(prefix, key)),
        entity,
      ).toBe(true);
    }
  });

  it('name no other entity', () => {
    expect(Object.keys(commitsLive).toSorted()).toEqual(['run', 'ticket', 'worktree']);
  });
});
