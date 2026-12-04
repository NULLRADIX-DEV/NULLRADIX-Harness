import type { QueryClient } from '@tanstack/react-query';
import { runHolding } from '../runs/activeWork';
import { runsQuery } from '../runs/queries';
import { COLUMN_LABELS } from '../tickets/labels';
import { startsRun } from '../tickets/runColumns';
import { ticketQuery } from '../tickets/queries';
import { holdReason } from './hold';

// Why an Undo must not move the ticket now, read afresh, or null: a run may have taken it.
export async function undoBlock(queryClient: QueryClient, key: string): Promise<string | null> {
  const [detail, runs] = await Promise.all([
    queryClient.query({ ...ticketQuery(key), staleTime: 0 }).catch(() => undefined),
    queryClient.query({ ...runsQuery(), staleTime: 0 }).catch(() => undefined),
  ]);
  const status = detail?.ticket.status;
  if (status !== undefined && startsRun(status)) {
    return `in ${COLUMN_LABELS[status]} now, a run has started`;
  }
  const hold = runs === undefined ? undefined : runHolding(runs, key);
  return hold === undefined ? null : holdReason(hold);
}

// What a single Undo says when it does not move the ticket.
export function notUndone(key: string, reason: string): string {
  return `${key} is ${reason}; the move was not undone.`;
}
