import { queryOptions, useMutation, useQueryClient, type QueryClient } from '@tanstack/react-query';
import { useState } from 'react';
import { api, type components } from '../../../shared/api/client';
import { ApiProblemError, unwrap, unwrapEmpty } from '../../../shared/api/errors';
import { docKeys } from '../queries';

export type DocComment = components['schemas']['DocCommentDto'];
export type DocCommentList = components['schemas']['DocCommentListDto'];
export type CreateDocComment = components['schemas']['CreateDocComment'];

// Under the keys of the docs page, so a `doc` change of the feed reads the comments again.
export const docCommentKeys = {
  board: (boardId: string) => [...docKeys.all, 'comments', boardId] as const,
  list: (boardId: string, path: string) => [...docCommentKeys.board(boardId), path] as const,
};

const COMMENTS = '/api/v1/projects/{projectId}/boards/{boardId}/docs/comments';
const COMMENT = '/api/v1/projects/{projectId}/boards/{boardId}/docs/comments/{commentId}';
const RESOLVE = '/api/v1/projects/{projectId}/boards/{boardId}/docs/comments/{commentId}/resolve';
const REOPEN = '/api/v1/projects/{projectId}/boards/{boardId}/docs/comments/{commentId}/reopen';

// Both open and resolved ones, so the tabs and their counts come from one read.
export function docCommentsQuery(projectId: string, boardId: string, path: string) {
  return queryOptions({
    queryKey: docCommentKeys.list(boardId, path),
    queryFn: async () =>
      unwrap(
        await api.GET(COMMENTS, {
          params: { path: { projectId, boardId }, query: { path, status: 'all' } },
        }),
      ),
  });
}

// The comments changed since they were read: another writer got there first.
export function isCommentChanged(error: unknown): error is ApiProblemError {
  return (
    error instanceof ApiProblemError &&
    (error.code === 'version-conflict' || error.code === 'doc-comments-changed')
  );
}

// The comments file of the document is not valid and the daemon leaves it alone.
export function isCommentsUnreadable(error: unknown): boolean {
  return error instanceof ApiProblemError && error.code === 'doc-comments-unreadable';
}

// Puts a comment the daemon just answered with into the list, so the panel shows it at once.
function store(queryClient: QueryClient, boardId: string, comment: DocComment) {
  queryClient.setQueryData<DocCommentList>(docCommentKeys.list(boardId, comment.path), (list) => {
    if (list === undefined) return list;
    const known = list.items.some((item) => item.id === comment.id);
    return {
      ...list,
      items: known
        ? list.items.map((item) => (item.id === comment.id ? comment : item))
        : [...list.items, comment],
    };
  });
}

// A refused or half-finished write leaves the list older than the file, so it is read again.
function settled(queryClient: QueryClient, boardId: string) {
  return queryClient.invalidateQueries({ queryKey: docCommentKeys.board(boardId) });
}

// The comment as a new one, with the same text, passage and lines.
export function asNew(comment: DocComment): CreateDocComment {
  return {
    path: comment.path,
    text: comment.text,
    quote: comment.quote,
    ...(comment.heading == null ? {} : { heading: comment.heading }),
    ...(comment.startLine == null || comment.endLine == null
      ? {}
      : { startLine: comment.startLine, endLine: comment.endLine }),
  };
}

// Reads the comments of the document again after a change was refused.
export function useLoadCurrent(boardId: string, path: string) {
  const queryClient = useQueryClient();
  const [busy, setBusy] = useState(false);
  async function load() {
    setBusy(true);
    try {
      await queryClient.refetchQueries({ queryKey: docCommentKeys.list(boardId, path) });
    } finally {
      setBusy(false);
    }
  }
  return { busy, load };
}

interface Where {
  projectId: string;
  boardId: string;
}

export type CreateVars = Where & CreateDocComment;

export function useCreateComment() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: async ({ projectId, boardId, ...body }: CreateVars) =>
      unwrap(await api.POST(COMMENTS, { params: { path: { projectId, boardId } }, body })),
    onSuccess: (comment, { boardId }) => {
      store(queryClient, boardId, comment);
    },
    onSettled: (_data, _error, { boardId }) => settled(queryClient, boardId),
  });
}

export type EditVars = Where & { id: string; version: number; text: string };

export function useEditComment() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: async ({ projectId, boardId, id, ...body }: EditVars) =>
      unwrap(
        await api.PATCH(COMMENT, {
          params: { path: { projectId, boardId, commentId: id } },
          body,
        }),
      ),
    onSuccess: (comment, { boardId }) => {
      store(queryClient, boardId, comment);
    },
    onSettled: (_data, _error, { boardId }) => settled(queryClient, boardId),
  });
}

export type ResolveVars = Where & { id: string; version: number; resolution: string | null };

export function useResolveComment() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: async ({ projectId, boardId, id, ...body }: ResolveVars) =>
      unwrap(
        await api.POST(RESOLVE, {
          params: { path: { projectId, boardId, commentId: id } },
          body,
        }),
      ),
    onSuccess: (comment, { boardId }) => {
      store(queryClient, boardId, comment);
    },
    onSettled: (_data, _error, { boardId }) => settled(queryClient, boardId),
  });
}

export type ReopenVars = Where & { id: string; version: number };

export function useReopenComment() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: async ({ projectId, boardId, id, version }: ReopenVars) =>
      unwrap(
        await api.POST(REOPEN, {
          params: { path: { projectId, boardId, commentId: id } },
          body: { version },
        }),
      ),
    onSuccess: (comment, { boardId }) => {
      store(queryClient, boardId, comment);
    },
    onSettled: (_data, _error, { boardId }) => settled(queryClient, boardId),
  });
}

export type DeleteVars = Where & { id: string; path: string; version: number };

export function useDeleteComment() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: async ({ projectId, boardId, id, version }: DeleteVars) => {
      unwrapEmpty(
        await api.DELETE(COMMENT, {
          params: { path: { projectId, boardId, commentId: id }, query: { version } },
        }),
      );
    },
    onSuccess: (_data, { boardId, path, id }) => {
      queryClient.setQueryData<DocCommentList>(docCommentKeys.list(boardId, path), (list) =>
        list === undefined ? list : { ...list, items: list.items.filter((item) => item.id !== id) },
      );
    },
    onSettled: (_data, _error, { boardId }) => settled(queryClient, boardId),
  });
}
