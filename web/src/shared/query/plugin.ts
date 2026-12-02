import { queryOptions, useMutation, useQueryClient } from '@tanstack/react-query';
import { api, type components } from '../api/client';
import { unwrap } from '../api/errors';
import type { ChangeRegistry } from '../live/registry';

export type PluginStatus = components['schemas']['PluginDto'];
export type PluginAccount = components['schemas']['PluginAccountDto'];
export type PluginInstall = components['schemas']['PluginInstallDto'];

export const pluginKeys = {
  all: ['plugin'] as const,
};

// An install records a setting change; the accounts and the customizations shape what it does.
export const pluginLive: ChangeRegistry = {
  setting: [pluginKeys.all],
  account: [pluginKeys.all],
  customization: [pluginKeys.all],
};

export function pluginQuery() {
  return queryOptions({
    queryKey: pluginKeys.all,
    queryFn: async () => unwrap(await api.GET('/api/v1/plugin')),
  });
}

export function useInstallPlugin() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: async () => unwrap(await api.POST('/api/v1/plugin/install')),
    onSettled: () => queryClient.invalidateQueries({ queryKey: pluginKeys.all }),
  });
}
