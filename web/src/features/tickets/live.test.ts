import { describe, expect, it } from 'vitest';
import { liveRegistry } from '../../app/liveRegistry';
import { ticketKeys } from './queries';

function covered(entity: string, key: readonly unknown[]): boolean {
  return (liveRegistry[entity] ?? []).some((prefix) =>
    prefix.every((part, index) => key[index] === part),
  );
}

describe('the cards on the change feed', () => {
  it('reload when a worktree changes, since a done card waits for the merge of its worktree', () => {
    expect(covered('worktree', ticketKeys.list('board-1'))).toBe(true);
  });

  it('leave the open ticket alone when a worktree changes', () => {
    expect(covered('worktree', ticketKeys.detail('ARC-1'))).toBe(false);
  });

  it('reload when a ticket changes', () => {
    expect(covered('ticket', ticketKeys.list('board-1'))).toBe(true);
    expect(covered('ticket', ticketKeys.detail('ARC-1'))).toBe(true);
  });
});
