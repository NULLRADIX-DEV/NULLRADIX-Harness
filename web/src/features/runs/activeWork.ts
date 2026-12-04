import { useQuery } from '@tanstack/react-query';
import { useMemo } from 'react';
import { sessionsQuery, type Session } from '../sessions/queries';
import { isActive, runsQuery, type Run, type RunKind } from './queries';

export type WorkKind = RunKind | 'waiting';

export interface ActiveWork {
  source: 'run' | 'session';
  id: string;
  ticketKey: string;
  // The ticket title is known only from a linked session.
  title: string | null;
  kind: WorkKind;
  label: string;
  startedAt: number;
  model: string | null;
  accountId: string | null;
}

export const KIND_LABELS: Readonly<Record<WorkKind, string>> = {
  work: 'Working',
  research: 'Researching',
  merge: 'Merging',
  plan: 'Planning',
  waiting: 'Waiting for input',
};

export function formatElapsed(millis: number): string {
  const total = Math.max(0, Math.floor(millis / 1000));
  const hours = Math.floor(total / 3600);
  const minutes = Math.floor((total % 3600) / 60);
  if (hours > 0) return `${String(hours)}h ${String(minutes).padStart(2, '0')}m`;
  if (minutes > 0) return `${String(minutes)}m ${String(total % 60).padStart(2, '0')}s`;
  return `${String(total)}s`;
}

function fromRun(run: Run): ActiveWork[] {
  const key = run.dispatch?.subjectKey;
  if (!run.dispatch || !key || !isActive(run.status)) return [];
  return [
    {
      source: 'run',
      id: run.id,
      ticketKey: key,
      title: null,
      kind: run.dispatch.kind,
      label: run.label,
      startedAt: run.startedAt ?? run.createdAt,
      model: run.dispatch.profile.model ?? null,
      accountId: run.dispatch.accountId ?? null,
    },
  ];
}

function fromSession(session: Session): ActiveWork[] {
  if (session.displayState !== 'running' && session.displayState !== 'waiting') return [];
  return session.tickets.map((ticket) => ({
    source: 'session',
    id: session.id,
    ticketKey: ticket.key,
    title: ticket.title,
    kind: session.displayState === 'waiting' ? 'waiting' : 'work',
    label: session.title ?? session.label,
    startedAt: session.startedAt,
    model: session.model ?? null,
    accountId: null,
  }));
}

// Every active run and session per linked ticket, newest first.
export function activeWorkOf(
  runs: readonly Run[] | undefined,
  sessions: readonly Session[] | undefined,
): ActiveWork[] {
  return [...(runs ?? []).flatMap(fromRun), ...(sessions ?? []).flatMap(fromSession)].sort(
    (a, b) => b.startedAt - a.startedAt,
  );
}

// The newest piece of work per ticket key.
export function newestPerTicket(items: readonly ActiveWork[]): ReadonlyMap<string, ActiveWork> {
  const byTicket = new Map<string, ActiveWork>();
  for (const item of items) if (!byTicket.has(item.ticketKey)) byTicket.set(item.ticketKey, item);
  return byTicket;
}

export interface ActiveWorkState {
  items: readonly ActiveWork[];
  byTicket: ReadonlyMap<string, ActiveWork>;
  // The newest run per ticket: the work that holds a card on the board.
  runByTicket: ReadonlyMap<string, ActiveWork>;
  pending: boolean;
}

function runWork(runs: readonly Run[]): ActiveWork[] {
  return runs.flatMap(fromRun);
}

function sessionWork(sessions: readonly Session[]): ActiveWork[] {
  return sessions.flatMap(fromSession);
}

// Once per view; it re-renders only when the work changes, not on every session event.
export function useActiveWork(): ActiveWorkState {
  const runs = useQuery({ ...runsQuery(), select: runWork });
  const sessions = useQuery({ ...sessionsQuery(), select: sessionWork });
  const items = useMemo(
    () =>
      [...(runs.data ?? []), ...(sessions.data ?? [])].sort((a, b) => b.startedAt - a.startedAt),
    [runs.data, sessions.data],
  );
  const byTicket = useMemo(() => newestPerTicket(items), [items]);
  const runByTicket = useMemo(() => newestPerTicket(runs.data ?? []), [runs.data]);
  return { items, byTicket, runByTicket, pending: runs.isPending || sessions.isPending };
}
