import { queryOptions, useMutation, useQueryClient } from '@tanstack/react-query';
import { api, type components } from '../../../shared/api/client';
import { unwrap } from '../../../shared/api/errors';
import { useInvalidate } from '../../../shared/query/useInvalidate';
import { memoryKeys } from '../queries';

export type CodeLink = components['schemas']['MemoryCodeLinkDto'];
export type CodeLinkKind = components['schemas']['MemoryCodeLinkKindDto'];
export type AddCodeLinkInput = Omit<components['schemas']['AddMemoryCodeLink'], 'version'>;

// The most links an entry holds, as the daemon counts them.
export const CODE_LINKS_MAX = 50;

// Under the memory prefix, so a change of the entry refetches its links too.
export const codeLinkKeys = {
  list: (id: string) => [...memoryKeys.all, 'code-links', id] as const,
};

export function codeLinksQuery(id: string) {
  return queryOptions({
    queryKey: codeLinkKeys.list(id),
    queryFn: async () =>
      unwrap(
        await api.GET('/api/v1/memory/{id}/code-links', {
          params: { path: { id } },
        }),
      ).items,
  });
}

export interface AddCodeLinkVars {
  id: string;
  version: number;
  link: AddCodeLinkInput;
}

export interface RemoveCodeLinkVars {
  id: string;
  version: number;
  link: number;
}

// Stores the entry of the answer so the next write starts from its version.
export function useAddCodeLink() {
  const queryClient = useQueryClient();
  const changed = useInvalidate(memoryKeys.all);
  return useMutation({
    mutationFn: async ({ id, version, link }: AddCodeLinkVars) =>
      unwrap(
        await api.POST('/api/v1/memory/{id}/code-links', {
          params: { path: { id } },
          body: { ...link, version },
        }),
      ),
    onSuccess: (added) => {
      queryClient.setQueryData(memoryKeys.detail(added.entry.id), added.entry);
    },
    onSettled: changed,
  });
}

export function useRemoveCodeLink() {
  const queryClient = useQueryClient();
  const changed = useInvalidate(memoryKeys.all);
  return useMutation({
    mutationFn: async ({ id, version, link }: RemoveCodeLinkVars) =>
      unwrap(
        await api.DELETE('/api/v1/memory/{id}/code-links/{link}', {
          params: { path: { id, link }, query: { version } },
        }),
      ),
    onSuccess: (memory) => {
      queryClient.setQueryData(memoryKeys.detail(memory.id), memory);
    },
    onSettled: changed,
  });
}

// Where a link points, as one line: the symbol in its file, or the file.
export function linkLabel(link: { path: string; symbol?: string | null }): string {
  return link.symbol === undefined || link.symbol === null
    ? link.path
    : `${link.symbol} in ${link.path}`;
}
