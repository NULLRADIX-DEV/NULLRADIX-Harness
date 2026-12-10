import { useQueryClient } from '@tanstack/react-query';
import { useNavigate } from 'react-router';
import { problemFix, type ProblemFix } from '../../shared/api/problemFixes';
import { runLimited } from '../../shared/lib/runLimited';
import { useToast } from '../../shared/ui/Toast';
import { useActiveWork } from '../runs/activeWork';
import { COLUMN_LABELS, PRIORITY_LABELS } from '../tickets/labels';
import {
  ticketQuery,
  useMoveTicket,
  useUpdateTicket,
  type Column,
  type Priority,
  type TicketCard,
} from '../tickets/queries';
import { movable, listKeys, partialMessage, tickets, type Tally } from './bulkRules';
import { cardCache } from './cardCache';
import { runOf, startsRun, undoable } from '../tickets/runColumns';
import { statusOf } from './dragRules';
import { holdOf, holdReason } from './hold';
import { undoBlock } from './lateUndo';
import { useScheduleDelete } from '../tickets/pendingDeletes';
import { ticketProblem } from './messages';
import { selection } from './selectionStore';

const CONCURRENCY = 4;

interface Op {
  patch: (card: TicketCard) => TicketCard;
  // Returns the version the ticket has after the change.
  call: (card: TicketCard) => Promise<number>;
  // A failure keeps the reason of the daemon, as when the move starts a run.
  explain?: boolean;
}

// A ticket the change leaves alone, with the reason.
interface Skip {
  skip: string;
}

// A ticket that already has the value counts as done without a request.
const UNCHANGED: Op = { patch: (card) => card, call: (card) => Promise.resolve(card.version) };

type Outcome =
  | { key: string; kind: 'ok'; previous: TicketCard }
  | { key: string; kind: 'failed' | 'skipped'; note?: string; error?: unknown };

// The one fix that every failed ticket shares, else null.
function sharedFix(outcomes: readonly Outcome[], boardId: string): ProblemFix | null {
  const fixes = outcomes.flatMap((outcome) =>
    outcome.kind === 'failed' ? [problemFix(outcome.error, { boardId })] : [],
  );
  const [first] = fixes;
  if (!first || fixes.some((fix) => fix?.to !== first.to)) return null;
  return first;
}

function tallyOf(outcomes: readonly Outcome[]): Tally {
  const keysOf = (kind: Outcome['kind']) =>
    outcomes.filter((outcome) => outcome.kind === kind).map((outcome) => outcome.key);
  const notes = outcomes.flatMap((outcome) =>
    outcome.kind !== 'ok' && outcome.note !== undefined ? [`${outcome.key}: ${outcome.note}`] : [],
  );
  return {
    ok: keysOf('ok').length,
    failed: keysOf('failed'),
    skipped: keysOf('skipped'),
    ...(notes.length > 0 ? { notes } : {}),
  };
}

// Changes many tickets with the single-ticket mutations, a few at a time, with one summary toast.
export function useBulk(boardId: string) {
  const queryClient = useQueryClient();
  const move = useMoveTicket();
  const update = useUpdateTicket();
  const scheduleDelete = useScheduleDelete();
  const toast = useToast();
  const navigate = useNavigate();
  const { listKey, cardOf, put } = cardCache(queryClient, boardId);
  // the runs that hold a card, as of the last render
  const { shown } = useActiveWork();

  const moveOp = (status: NonNullable<ReturnType<typeof statusOf>>, column: Column): Op => ({
    explain: startsRun(status),
    patch: (card) => ({ ...card, status, column }),
    call: async (card) =>
      (await move.mutateAsync({ key: card.key, version: card.version, status })).version,
  });
  const priorityOp = (priority: Priority): Op => ({
    patch: (card) => ({ ...card, priority }),
    call: async (card) =>
      (
        await update.mutateAsync({
          key: card.key,
          version: card.version,
          change: { priority },
        })
      ).ticket.version,
  });
  const labelsOp = (labels: (card: TicketCard) => string[]): Op => ({
    patch: (card) => ({ ...card, labels: labels(card) }),
    call: async (card) =>
      (
        await update.mutateAsync({
          key: card.key,
          version: card.version,
          change: { labels: labels(card) },
        })
      ).ticket.version,
  });

  // Optimistic like the single move: the card changes now and goes back when the daemon refuses.
  async function apply(key: string, op: Op): Promise<Outcome> {
    const card = cardOf(key);
    if (card === undefined) return { key, kind: 'failed' };
    await queryClient.cancelQueries({ queryKey: listKey });
    const next = op.patch(card);
    put(next);
    try {
      put({ ...next, version: await op.call(card) });
    } catch (error) {
      put(card);
      const note = op.explain ? ticketProblem(error, card) : null;
      return { key, kind: 'failed', error, ...(note === null ? {} : { note }) };
    }
    return { key, kind: 'ok', previous: card };
  }

  // `guard` says why a ticket is left as it is now, read afresh when the Undo runs.
  function undoer(
    verb: string,
    restore: (previous: TicketCard) => Op,
    guard?: (key: string) => Promise<string | null>,
  ) {
    return (done: readonly Outcome[]) => async () => {
      const outcomes = await runLimited(done, CONCURRENCY, async (outcome): Promise<Outcome> => {
        if (outcome.kind !== 'ok') return outcome;
        const block = guard === undefined ? null : await guard(outcome.key);
        if (block !== null) return { key: outcome.key, kind: 'skipped', note: block };
        return apply(outcome.key, restore(outcome.previous));
      });
      const tally = tallyOf(outcomes);
      if (tally.failed.length === 0 && tally.skipped.length === 0) {
        toast({ message: `Restored ${tickets(tally.ok)}` });
      } else {
        toast({
          message: partialMessage(verb, tally),
          ...(tally.failed.length > 0 ? { tone: 'danger' as const } : {}),
        });
      }
    };
  }

  function report(
    done: string,
    partial: string,
    outcomes: readonly Outcome[],
    undo?: () => Promise<void>,
    moved = '',
    keep?: readonly string[],
  ) {
    const tally = tallyOf(outcomes);
    const clean = tally.failed.length === 0 && tally.skipped.length === 0;
    const fix = tally.ok === 0 ? sharedFix(outcomes, boardId) : null;
    const action =
      undo !== undefined && tally.ok > 0
        ? {
            label: 'Undo',
            onAction: () => {
              void undo();
            },
          }
        : fix
          ? {
              label: fix.label,
              onAction: () => {
                void navigate(fix.to);
              },
            }
          : undefined;
    toast({
      message: clean ? done : partialMessage(partial, tally, moved),
      ...(tally.failed.length > 0 ? { tone: 'danger' as const } : {}),
      ...(action ? { action } : {}),
    });
    // a retry starts from the tickets that failed
    selection.replace(keep ?? tally.failed);
  }

  async function run(
    keys: readonly string[],
    opFor: (key: string) => Op | Skip | null | Promise<Op | Skip | null>,
  ): Promise<Outcome[]> {
    return runLimited(keys, CONCURRENCY, async (key): Promise<Outcome> => {
      const op = await opFor(key);
      if (op === null) return { key, kind: 'skipped' };
      if ('skip' in op) return { key, kind: 'skipped', note: op.skip };
      return apply(key, op);
    });
  }

  async function hasAcceptance(key: string): Promise<boolean> {
    const detail = await queryClient.query(ticketQuery(key)).catch(() => null);
    return detail !== null && detail.ticket.acceptance.trim() !== '';
  }

  // a run may have taken a ticket since the move
  const undoMove = undoer(
    'Restored',
    (previous) => moveOp(previous.status, previous.column),
    (key) => undoBlock(queryClient, key),
  );
  const undoPriority = undoer('Restored', (previous) => priorityOp(previous.priority));
  const undoLabels = undoer('Restored', (previous) => labelsOp(() => previous.labels));

  return {
    // Resolves to the keys that moved; `keep: 'moved'` leaves them selected for the next step.
    async moveTo(
      keys: readonly string[],
      column: Column,
      options: { keep?: 'failed' | 'moved' } = {},
    ): Promise<readonly string[]> {
      const status = statusOf(column);
      if (status === null) return [];
      const outcomes = await run(keys, async (key) => {
        const card = cardOf(key);
        if (card === undefined || !movable(card, column)) return null;
        // a run holds the ticket: it stays where it is
        const hold = holdOf(shown.get(key));
        if (hold !== undefined) return { skip: holdReason(hold) };
        // Done needs acceptance; the ticket is skipped, not guessed
        if (status === 'done' && !(await hasAcceptance(key))) return null;
        return moveOp(status, column);
      });
      const moved = outcomes.filter((outcome) => outcome.kind === 'ok');
      const kind = runOf(status);
      // what the part that moved did: it started a run each
      const started =
        kind === null || moved.length === 0
          ? ''
          : `; the ${kind} ${moved.length === 1 ? 'run' : 'runs'} started`;
      const previous = moved.map((outcome) => outcome.previous.status);
      report(
        `Moved ${tickets(outcomes.length)} to ${COLUMN_LABELS[column]}${started}`,
        'Moved',
        outcomes,
        undoable(status, previous) ? undoMove(outcomes) : undefined,
        started,
        options.keep === 'moved' ? moved.map((outcome) => outcome.key) : undefined,
      );
      return moved.map((outcome) => outcome.key);
    },

    async setPriority(keys: readonly string[], priority: Priority) {
      const outcomes = await run(keys, (key) =>
        cardOf(key)?.priority === priority ? UNCHANGED : priorityOp(priority),
      );
      report(
        `Set ${tickets(outcomes.length)} to ${PRIORITY_LABELS[priority]} priority`,
        'Set priority on',
        outcomes,
        undoPriority(outcomes),
      );
    },

    async addLabel(keys: readonly string[], label: string) {
      const outcomes = await run(keys, (key) =>
        cardOf(key)?.labels.includes(label) === true
          ? UNCHANGED
          : labelsOp((card) => [...card.labels, label]),
      );
      report(
        `Added ${label} to ${tickets(outcomes.length)}`,
        'Labelled',
        outcomes,
        undoLabels(outcomes),
      );
    },

    // Hides the tickets behind one toast with Undo; the deletes go out when the toast ends.
    deleteAll(keys: readonly string[]) {
      const cards = keys.flatMap((key) => cardOf(key) ?? []);
      const missing = keys.filter((key) => cardOf(key) === undefined);
      if (cards.length > 0) {
        scheduleDelete(
          cards.map(({ key, version }) => ({ key, version })),
          `Deleted ${tickets(cards.length)}`,
        );
      }
      if (missing.length > 0) {
        toast({
          message: `Not deleted - ${String(missing.length)} failed: ${listKeys(missing)}`,
          tone: 'danger',
        });
      }
      selection.replace([]);
    },
  };
}
