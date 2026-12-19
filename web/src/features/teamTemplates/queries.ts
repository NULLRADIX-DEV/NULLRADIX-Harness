import { queryOptions, useMutation } from '@tanstack/react-query';
import { api, type components } from '../../shared/api/client';
import { unwrap, unwrapEmpty } from '../../shared/api/errors';
import type { ChangeRegistry } from '../../shared/live/registry';
import { useInvalidate } from '../../shared/query/useInvalidate';

export type TeamTemplate = components['schemas']['TeamTemplateDto'];
export type TemplateSeat = components['schemas']['TemplateSeatDto'];
export type TeamSettings = components['schemas']['TeamSettingsDto'];
export type CreateTeamTemplate = components['schemas']['CreateTeamTemplate'];
export type UpdateTeamTemplate = components['schemas']['UpdateTeamTemplate'];

// The project id of a scope, or none for the global one.
export type Scope = string | null;

export const teamKeys = {
  all: ['team-templates'] as const,
  list: (scope: Scope) => [...teamKeys.all, 'list', scope] as const,
  settings: (scope: Scope) => [...teamKeys.all, 'settings', scope] as const,
};

// Templates and the switch share one change entity; a profile change can void a template.
export const teamTemplatesLive: ChangeRegistry = {
  'team-template': [teamKeys.all],
  'dispatcher-config': [teamKeys.all],
  project: [teamKeys.all],
};

const queryOf = (scope: Scope) => ({
  params: { query: scope === null ? {} : { projectId: scope } },
});

// The templates of a scope: a project's own, then the global ones.
export function teamTemplatesQuery(scope: Scope) {
  return queryOptions({
    queryKey: teamKeys.list(scope),
    queryFn: async () => unwrap(await api.GET('/api/v1/team-templates', queryOf(scope))).items,
  });
}

export function teamSettingsQuery(scope: Scope) {
  return queryOptions({
    queryKey: teamKeys.settings(scope),
    queryFn: async () => unwrap(await api.GET('/api/v1/team-settings', queryOf(scope))),
  });
}

export interface PutSettingsInput {
  scope: Scope;
  // none removes the override of a project
  byDefault: boolean | null;
  version: number;
}

export function usePutTeamSettings() {
  const invalidate = useInvalidate(teamKeys.all);
  return useMutation({
    mutationFn: async ({ scope, byDefault, version }: PutSettingsInput) =>
      unwrap(
        await api.PUT('/api/v1/team-settings', {
          body: { projectId: scope, byDefault, version },
        }),
      ),
    onSettled: invalidate,
  });
}

export function useCreateTeamTemplate() {
  const invalidate = useInvalidate(teamKeys.all);
  return useMutation({
    mutationFn: async (body: CreateTeamTemplate) =>
      unwrap(await api.POST('/api/v1/team-templates', { body })),
    onSettled: invalidate,
  });
}

export function useUpdateTeamTemplate() {
  const invalidate = useInvalidate(teamKeys.all);
  return useMutation({
    mutationFn: async ({ id, body }: { id: string; body: UpdateTeamTemplate }) =>
      unwrap(await api.PATCH('/api/v1/team-templates/{id}', { params: { path: { id } }, body })),
    onSettled: invalidate,
  });
}

export function useDeleteTeamTemplate() {
  const invalidate = useInvalidate(teamKeys.all);
  return useMutation({
    mutationFn: async ({ id, version }: { id: string; version: number }) => {
      unwrapEmpty(
        await api.DELETE('/api/v1/team-templates/{id}', {
          params: { path: { id }, query: { version } },
        }),
      );
    },
    onSettled: invalidate,
  });
}
