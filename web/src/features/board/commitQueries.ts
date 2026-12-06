import { queryOptions } from '@tanstack/react-query';
import { api, type components } from '../../shared/api/client';
import { unwrap } from '../../shared/api/errors';
import type { ChangeRegistry } from '../../shared/live/registry';

export type BranchCommit = components['schemas']['BranchCommitDto'];
export type BranchCommits = components['schemas']['BranchCommitsDto'];

// What the daemon says for a ticket that never had a branch; it is no failure to note.
export const NO_BRANCH_REASON = 'the ticket has no branch and no merged commit';

export const commitKeys = {
  all: ['commits'] as const,
  of: (ticketKey: string) => [...commitKeys.all, ticketKey] as const,
};

// The branch is set on the ticket, merges land on the worktree and runs add commits.
export const commitsLive: ChangeRegistry = {
  ticket: [commitKeys.all],
  worktree: [commitKeys.all],
  run: [commitKeys.all],
};

export function ticketCommitsQuery(ticketKey: string) {
  return queryOptions({
    queryKey: commitKeys.of(ticketKey),
    queryFn: async () =>
      unwrap(
        await api.GET('/api/v1/tickets/{ticketKey}/commits', {
          params: { path: { ticketKey } },
        }),
      ),
  });
}
