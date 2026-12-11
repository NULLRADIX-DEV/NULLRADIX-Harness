import { queryOptions } from '@tanstack/react-query';
import { api, type components } from '../../../shared/api/client';
import { unwrap } from '../../../shared/api/errors';
import type { ChangeRegistry } from '../../../shared/live/registry';
import { docKeys } from '../queries';

export type SpecProgress = components['schemas']['SpecProgressDto'];
export type DocTicket = components['schemas']['DocTicketDto'];
export type DocTickets = components['schemas']['DocTicketsDto'];

// Under the keys of the docs page, so a `doc`, `board` or `repository` change reads them again.
export const progressKeys = {
  all: [...docKeys.all, 'progress'] as const,
  specs: (projectId: string, boardId: string | null) =>
    [...progressKeys.all, 'specs', projectId, boardId] as const,
  tickets: (boardId: string, path: string) =>
    [...progressKeys.all, 'tickets', boardId, path] as const,
};

// A ticket that changes moves the counts of its spec and the tickets of its document.
export const progressLive: ChangeRegistry = {
  ticket: [progressKeys.all],
};

// With a board only its specs are listed; the counts stay project-wide.
export function specProgressQuery(projectId: string, boardId: string | null = null) {
  return queryOptions({
    queryKey: progressKeys.specs(projectId, boardId),
    queryFn: async () =>
      unwrap(
        await api.GET('/api/v1/projects/{projectId}/spec-progress', {
          params: { path: { projectId }, query: boardId === null ? {} : { boardId } },
        }),
      ),
  });
}

// Only for a document the list names: any other path is no document of the board.
export function docTicketsQuery(projectId: string, boardId: string, path: string) {
  return queryOptions({
    queryKey: progressKeys.tickets(boardId, path),
    queryFn: async () =>
      unwrap(
        await api.GET('/api/v1/projects/{projectId}/boards/{boardId}/docs/tickets', {
          params: { path: { projectId, boardId }, query: { path } },
        }),
      ),
  });
}
