import { queryOptions, useQuery } from '@tanstack/react-query';
import { api, type components } from '../../shared/api/client';
import { unwrap } from '../../shared/api/errors';
import type { ChangeRegistry } from '../../shared/live/registry';

export type TeamMessage = components['schemas']['TeamMessageDto'];

// The daemon's page size; 25 pages of 200 hold the 5000 messages of a channel (CHANNEL_MAX).
export const TEAM_PAGE = 200;
export const TEAM_PAGES_MAX = 25;

export const teamMessageKeys = {
  all: ['run-team-messages'] as const,
  run: (runId: string) => [...teamMessageKeys.all, runId] as const,
};

// A new message changes what a run shows; the end of a run is handled by its timeline.
export const teamMessagesLive: ChangeRegistry = {
  'team-message': [teamMessageKeys.all],
};

// What the run wrote or was sent in its lifetime; empty for a run outside any team.
export function runTeamMessagesQuery(runId: string) {
  return queryOptions({
    queryKey: teamMessageKeys.run(runId),
    queryFn: async () => {
      const found: TeamMessage[] = [];
      let after = 0;
      for (let page = 0; page < TEAM_PAGES_MAX; page += 1) {
        const body = unwrap(
          await api.GET('/api/v1/runs/{id}/team-messages', {
            params: { path: { id: runId }, query: { after, limit: TEAM_PAGE } },
          }),
        );
        found.push(...body.items);
        const last = body.items.at(-1);
        if (!body.more || last === undefined) break;
        after = last.seq;
      }
      return found;
    },
  });
}

// Read only for a run that belongs to a team.
export function useRunTeamMessages(runId: string, inTeam: boolean) {
  return useQuery({ ...runTeamMessagesQuery(runId), enabled: inTeam });
}
