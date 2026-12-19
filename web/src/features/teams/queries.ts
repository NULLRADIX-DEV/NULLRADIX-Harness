import { queryOptions, useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { api, type components } from '../../shared/api/client';
import { unwrap } from '../../shared/api/errors';
import type { ChangeRegistry } from '../../shared/live/registry';
import { useInvalidate } from '../../shared/query/useInvalidate';
import { boardKeys } from '../boards/queries';
import { ticketKeys } from '../tickets/queries';

export type Team = components['schemas']['TeamDto'];
export type TeamCard = components['schemas']['TeamCardDto'];
export type TeamState = components['schemas']['TeamStateDto'];
export type TeamPart = components['schemas']['TeamPartDto'];
export type TeamMember = components['schemas']['TeamMemberDto'];
export type TeamRound = components['schemas']['TeamRoundDto'];
export type TeamMessage = components['schemas']['TeamMessageDto'];
export type RunTeam = components['schemas']['RunTeamDto'];
export type ResumeInput = Omit<components['schemas']['ResumeTeam'], 'version'>;
export type TeamRole = components['schemas']['TeamRoleDto'];

export const teamKeys = {
  all: ['teams'] as const,
  cardsAll: () => [...teamKeys.all, 'cards'] as const,
  cards: (boardId: string) => [...teamKeys.cardsAll(), boardId] as const,
  detailAll: () => [...teamKeys.all, 'detail'] as const,
  detail: (ticketKey: string) => [...teamKeys.detailAll(), ticketKey] as const,
  messagesAll: () => [...teamKeys.all, 'messages'] as const,
  messages: (ticketKey: string) => [...teamKeys.messagesAll(), ticketKey] as const,
};

// A run change moves the spend of a team; a ticket change can stop it from outside.
export const teamsLive: ChangeRegistry = {
  team: [teamKeys.cardsAll(), teamKeys.detailAll()],
  'team-message': [teamKeys.messagesAll()],
  run: [teamKeys.detailAll()],
  ticket: [teamKeys.cardsAll()],
};

// The newest team of each ticket of a board, read once for all its cards.
export function teamCardsQuery(boardId: string) {
  return queryOptions({
    queryKey: teamKeys.cards(boardId),
    queryFn: async () =>
      unwrap(await api.GET('/api/v1/teams', { params: { query: { boardId } } })).items,
  });
}

// The newest team of a ticket; a ticket without one answers 404.
export function teamQuery(ticketKey: string) {
  return queryOptions({
    queryKey: teamKeys.detail(ticketKey),
    queryFn: async () =>
      unwrap(
        await api.GET('/api/v1/tickets/{ticketKey}/team', {
          params: { path: { ticketKey } },
        }),
      ),
  });
}

// Pages of the channel are read until the end; the cap is the channel limit of the daemon.
const PAGE = 200;
const PAGES_MAX = 25;

// The channel of a ticket, oldest first; a change reads only the messages after the last one known.
export function useTeamMessages(ticketKey: string) {
  const client = useQueryClient();
  return useQuery({
    queryKey: teamKeys.messages(ticketKey),
    queryFn: async (): Promise<TeamMessage[]> => {
      const items = [...(client.getQueryData<TeamMessage[]>(teamKeys.messages(ticketKey)) ?? [])];
      for (let page = 0; page < PAGES_MAX; page += 1) {
        const read = unwrap(
          await api.GET('/api/v1/tickets/{ticketKey}/team-messages', {
            params: {
              path: { ticketKey },
              query: { after: items.at(-1)?.seq ?? 0, limit: PAGE },
            },
          }),
        );
        items.push(...read.items);
        if (!read.more) break;
      }
      return items;
    },
  });
}

export function usePostTeamMessage(ticketKey: string) {
  const invalidate = useInvalidate(teamKeys.messages(ticketKey));
  return useMutation({
    mutationFn: async (input: { body: string; to?: string }) =>
      unwrap(
        await api.POST('/api/v1/tickets/{ticketKey}/team-messages', {
          params: { path: { ticketKey } },
          body: input,
        }),
      ),
    onSettled: invalidate,
  });
}

// A stop or a resume moves the ticket too, so the cards and the open ticket read again.
function useTeamChanged() {
  const teams = useInvalidate(teamKeys.all);
  const tickets = useInvalidate(ticketKeys.all);
  const boards = useInvalidate(boardKeys.all);
  return async () => {
    await Promise.all([teams(), tickets(), boards()]);
  };
}

export function useStopTeam(ticketKey: string) {
  const changed = useTeamChanged();
  return useMutation({
    mutationFn: async (version: number) =>
      unwrap(
        await api.POST('/api/v1/tickets/{ticketKey}/team/stop', {
          params: { path: { ticketKey } },
          body: { version },
        }),
      ),
    onSettled: changed,
  });
}

export function useResumeTeam(ticketKey: string) {
  const changed = useTeamChanged();
  return useMutation({
    mutationFn: async ({ version, ...input }: ResumeInput & { version: number }) =>
      unwrap(
        await api.POST('/api/v1/tickets/{ticketKey}/team/resume', {
          params: { path: { ticketKey } },
          body: { version, ...input },
        }),
      ),
    onSettled: changed,
  });
}
