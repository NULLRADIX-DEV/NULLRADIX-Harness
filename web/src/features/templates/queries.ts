import { queryOptions, useMutation } from '@tanstack/react-query';
import { api, type components } from '../../shared/api/client';
import { unwrap, unwrapEmpty } from '../../shared/api/errors';
import type { ChangeRegistry } from '../../shared/live/registry';
import { useInvalidate } from '../../shared/query/useInvalidate';

export type TicketTemplate = components['schemas']['TicketTemplateDto'];
export type TicketTemplates = components['schemas']['TicketTemplatesDto'];

export interface PutTicketTemplatesInput {
  projectId: string;
  version: number;
  items: TicketTemplate[];
}

export interface RestoreTicketTemplatesInput {
  projectId: string;
  version: number;
}

export const templateKeys = {
  all: ['ticket-templates'] as const,
  project: (projectId: string) => [...templateKeys.all, projectId] as const,
};

export const templatesLive: ChangeRegistry = {
  setting: [templateKeys.all],
  project: [templateKeys.all],
};

export function ticketTemplatesQuery(projectId: string) {
  return queryOptions({
    queryKey: templateKeys.project(projectId),
    queryFn: async () =>
      unwrap(
        await api.GET('/api/v1/projects/{projectId}/ticket-templates', {
          params: { path: { projectId } },
        }),
      ),
  });
}

export function usePutTicketTemplates() {
  const invalidate = useInvalidate(templateKeys.all);
  return useMutation({
    mutationFn: async ({ projectId, version, items }: PutTicketTemplatesInput) =>
      unwrap(
        await api.PUT('/api/v1/projects/{projectId}/ticket-templates', {
          params: { path: { projectId } },
          body: { version, items },
        }),
      ),
    onSettled: invalidate,
  });
}

export function useRestoreTicketTemplates() {
  const invalidate = useInvalidate(templateKeys.all);
  return useMutation({
    mutationFn: async ({ projectId, version }: RestoreTicketTemplatesInput) => {
      unwrapEmpty(
        await api.DELETE('/api/v1/projects/{projectId}/ticket-templates', {
          params: { path: { projectId }, query: { version } },
        }),
      );
    },
    onSettled: invalidate,
  });
}
