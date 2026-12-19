import { useQuery } from '@tanstack/react-query';
import { useMemo } from 'react';
import { sessionsQuery, type Session } from '../sessions/queries';
import { roleLabel } from '../teams/labels';
import type { RunTeam } from '../teams/queries';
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
  // The seat of a member run of a team.
  team?: RunTeam | undefined;
}

export const KIND_LABELS: Readonly<Record<WorkKind, string>> = {
  work: 'Working',
  research: 'Researching',
  merge: 'Merging',
  plan: 'Planning',
  orchestrate: 'Orchestrating',
  review: 'Reviewing',
  manage: 'Managing',
  waiting: 'Waiting for input',
};

// What the work is called: the role of a team member, else its kind.
export function workLabel(work: ActiveWork): string {
  return work.team ? roleLabel(work.team) : KIND_LABELS[work.kind];
}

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
      team: run.team ?? undefined,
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
  // The work a card shows: the newest run of a ticket if it has one, else its newest work.
  shown: ReadonlyMap<string, ActiveWork>;
  pending: boolean;
}

// The active runs, the newest first.
function runWork(runs: readonly Run[]): ActiveWork[] {
  return runs.flatMap(fromRun).sort((a, b) => b.startedAt - a.startedAt);
}

// The newest active run on a ticket, which holds it on the board.
export function runHolding(runs: readonly Run[], key: string): ActiveWork | undefined {
  return runWork(runs).find((work) => work.ticketKey === key);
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
  const shown = useMemo(
    () => new Map([...byTicket, ...newestPerTicket(runs.data ?? [])]),
    [byTicket, runs.data],
  );
  return { items, byTicket, shown, pending: runs.isPending || sessions.isPending };
}
