import { queryOptions, useMutation, useQueryClient } from '@tanstack/react-query';
import { useCallback } from 'react';
import { api, type components } from '../../shared/api/client';
import { unwrap, unwrapEmpty } from '../../shared/api/errors';
import type { ChangeRegistry } from '../../shared/live/registry';
import { useInvalidate } from '../../shared/query/useInvalidate';
import { boardKeys } from '../boards/queries';
import { runKeys } from '../runs/queries';
import { startsRun } from './runColumns';

export type Ticket = components['schemas']['TicketDto'];
export type TicketCard = components['schemas']['CardDto'];
export type TicketDetail = components['schemas']['TicketDetailDto'];
export type Step = components['schemas']['StepDto'];
export type HistoryLine = components['schemas']['HistoryDto'];
export type Comment = components['schemas']['CommentDto'];
export type Column = components['schemas']['ColumnDto'];
export type TicketStatus = components['schemas']['TicketStatusDto'];
export type Priority = components['schemas']['PriorityDto'];
export type CreateTicketInput = components['schemas']['CreateTicket'];
export type TicketChange = Omit<components['schemas']['UpdateTicket'], 'version'>;
export type StepChange = Omit<components['schemas']['ChangeStep'], 'version'>;

export const ticketKeys = {
  all: ['tickets'] as const,
  lists: () => [...ticketKeys.all, 'list'] as const,
  list: (boardId: string) => [...ticketKeys.lists(), boardId] as const,
  detail: (key: string) => [...ticketKeys.all, 'detail', key] as const,
};

const TICKET_LISTS = ticketKeys.lists();

// A ticket also moves its board's open count; a worktree decides if a done card awaits its merge.
export const ticketsLive: ChangeRegistry = {
  ticket: [ticketKeys.all, boardKeys.all],
  comment: [ticketKeys.all],
  worktree: [TICKET_LISTS],
};

// The cards of a board; a ticket loads its long texts only when it opens.
export function cardsQuery(boardId: string) {
  return queryOptions({
    queryKey: ticketKeys.list(boardId),
    // a board that failed to load tries again when the window comes back
    refetchOnWindowFocus: (query) => query.state.status === 'error',
    queryFn: async () =>
      unwrap(await api.GET('/api/v1/cards', { params: { query: { boardId } } })).items,
  });
}

export function ticketQuery(key: string) {
  return queryOptions({
    queryKey: ticketKeys.detail(key),
    queryFn: async () =>
      unwrap(
        await api.GET('/api/v1/tickets/{ticketKey}', { params: { path: { ticketKey: key } } }),
      ),
  });
}

function useTicketsChanged(lists: readonly string[] = ticketKeys.all) {
  const tickets = useInvalidate(lists);
  const boards = useInvalidate(boardKeys.all);
  return useCallback(async () => {
    await Promise.all([tickets(), boards()]);
  }, [tickets, boards]);
}

// Stores the answer so the next change starts from its version before the refetch lands.
function useDetailMutation<Vars>(mutationFn: (vars: Vars) => Promise<TicketDetail>) {
  const queryClient = useQueryClient();
  const changed = useTicketsChanged();
  return useMutation({
    mutationFn,
    onSuccess: (detail) => {
      queryClient.setQueryData(ticketKeys.detail(detail.ticket.key), detail);
    },
    onSettled: changed,
  });
}

export interface CreateTicketVars {
  projectId: string;
  boardId: string;
  input: CreateTicketInput;
}

export function useCreateTicket() {
  const changed = useTicketsChanged();
  return useMutation({
    mutationFn: async ({ projectId, boardId, input }: CreateTicketVars) =>
      unwrap(
        await api.POST('/api/v1/projects/{projectId}/boards/{boardId}/tickets', {
          params: { path: { projectId, boardId } },
          body: input,
        }),
      ),
    onSettled: changed,
  });
}

export interface UpdateTicketVars {
  key: string;
  version: number;
  change: TicketChange;
}

export function useUpdateTicket() {
  return useDetailMutation(async ({ key, version, change }: UpdateTicketVars) =>
    unwrap(
      await api.PATCH('/api/v1/tickets/{ticketKey}', {
        params: { path: { ticketKey: key } },
        body: { ...change, version },
      }),
    ),
  );
}

export interface MoveTicketVars {
  key: string;
  version: number;
  status: TicketStatus;
  acceptance?: string;
}

// The card of a moved ticket from the daemon's answer; a move leaves the long texts alone.
function movedCard(card: TicketCard, ticket: Ticket): TicketCard {
  return {
    ...card,
    title: ticket.title,
    status: ticket.status,
    priority: ticket.priority,
    labels: ticket.labels,
    assignee: ticket.assignee ?? null,
    needsPlanning: ticket.needsPlanning,
    blockedReason: ticket.blockedReason ?? null,
    version: ticket.version,
    column: ticket.column,
    waiting: ticket.waiting,
    dependsOpen: ticket.dependsOpen,
    stepsDone: ticket.stepsDone,
    stepsTotal: ticket.stepsTotal,
    openQuestions: ticket.openQuestions.map((question) => question.key),
  };
}

// The card moves on the answer unless a newer card came first; the refetch settles the rest.
export function useMoveTicket() {
  const queryClient = useQueryClient();
  const changed = useTicketsChanged();
  const runs = useInvalidate(runKeys.all);
  return useMutation({
    mutationFn: async ({ key, version, status, acceptance }: MoveTicketVars) =>
      unwrap(
        await api.POST('/api/v1/tickets/{ticketKey}/move', {
          params: { path: { ticketKey: key } },
          body: { status, version, ...(acceptance === undefined ? {} : { acceptance }) },
        }),
      ),
    onSuccess: (ticket, { status }) => {
      queryClient.setQueryData<TicketDetail>(
        ticketKeys.detail(ticket.key),
        (detail) => detail && { ...detail, ticket },
      );
      queryClient.setQueryData<TicketCard[]>(ticketKeys.list(ticket.boardId), (cards) =>
        cards?.map((card) =>
          card.key === ticket.key && card.version < ticket.version ? movedCard(card, ticket) : card,
        ),
      );
      // not awaited: the callers do not wait for the runs to load
      if (startsRun(status)) void runs();
    },
    onSettled: changed,
  });
}

export interface DeleteTicketVars {
  key: string;
  version: number;
}

// Deletes at once; the page closing sends it with `keepalive` so it outlives the page.
export async function deleteTicketNow(
  key: string,
  version: number,
  init?: { keepalive?: boolean },
): Promise<void> {
  unwrapEmpty(
    await api.DELETE('/api/v1/tickets/{ticketKey}', {
      params: { path: { ticketKey: key }, query: { version } },
      ...init,
    }),
  );
}

// Refetches the lists; the ticket itself only after a refusal, giving a retry its new version.
export function useDeleteTicket() {
  const queryClient = useQueryClient();
  const changed = useTicketsChanged(TICKET_LISTS);
  return useMutation({
    mutationFn: ({ key, version }: DeleteTicketVars) => deleteTicketNow(key, version),
    onError: (_error, { key }) =>
      queryClient.invalidateQueries({ queryKey: ticketKeys.detail(key) }),
    onSettled: changed,
  });
}

export interface ImportTicketsVars {
  projectId: string;
  boardId: string;
  ticketKeys: string[];
}

// The tickets leave their old board and join this one: every list and board count refetches.
export function useImportTickets() {
  const changed = useTicketsChanged();
  return useMutation({
    mutationFn: async ({ projectId, boardId, ticketKeys }: ImportTicketsVars) =>
      unwrap(
        await api.POST('/api/v1/projects/{projectId}/boards/{boardId}/ticket-imports', {
          params: { path: { projectId, boardId } },
          body: { ticketKeys },
        }),
      ),
    // the caller closes first; the lists refetch behind it
    onSettled: () => {
      void changed();
    },
  });
}

export interface AddStepVars {
  key: string;
  text: string;
  detail?: string;
}

export function useAddStep() {
  return useDetailMutation(async ({ key, text, detail }: AddStepVars) =>
    unwrap(
      await api.POST('/api/v1/tickets/{ticketKey}/steps', {
        params: { path: { ticketKey: key } },
        body: { text, ...(detail === undefined ? {} : { detail }) },
      }),
    ),
  );
}

// `expectText` is the text the step had when it was read; the daemon refuses a changed step.
export interface ChangeStepVars {
  key: string;
  id: string;
  change: StepChange;
}

export function useChangeStep() {
  return useDetailMutation(async ({ key, id, change }: ChangeStepVars) =>
    unwrap(
      await api.PATCH('/api/v1/tickets/{ticketKey}/steps/{stepId}', {
        params: { path: { ticketKey: key, stepId: id } },
        body: change,
      }),
    ),
  );
}

export interface RemoveStepVars {
  key: string;
  id: string;
  expectText: string;
}

export function useRemoveStep() {
  return useDetailMutation(async ({ key, id, expectText }: RemoveStepVars) =>
    unwrap(
      await api.DELETE('/api/v1/tickets/{ticketKey}/steps/{stepId}', {
        params: { path: { ticketKey: key, stepId: id }, query: { expectText } },
      }),
    ),
  );
}

export interface MoveStepVars {
  key: string;
  id: string;
  to: number;
  expectText: string;
}

export function useMoveStep() {
  return useDetailMutation(async ({ key, id, to, expectText }: MoveStepVars) =>
    unwrap(
      await api.POST('/api/v1/tickets/{ticketKey}/steps/{stepId}/move', {
        params: { path: { ticketKey: key, stepId: id } },
        body: { to, expectText },
      }),
    ),
  );
}

export interface AddCommentVars {
  key: string;
  body: string;
}

// The comment comes back alone; the detail refetches with it and the new version.
export function useAddComment() {
  const changed = useTicketsChanged();
  return useMutation({
    mutationFn: async ({ key, body }: AddCommentVars) =>
      unwrap(
        await api.POST('/api/v1/tickets/{ticketKey}/comments', {
          params: { path: { ticketKey: key } },
          body: { body },
        }),
      ),
    onSettled: changed,
  });
}
