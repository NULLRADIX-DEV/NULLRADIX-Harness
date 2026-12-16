import { useQueryClient } from '@tanstack/react-query';
import { useEffect, useRef, useState, type RefObject } from 'react';
import { isVersionConflict } from '../../shared/api/errors';
import { useToast } from '../../shared/ui/Toast';
import { PRIORITY_LABELS } from '../tickets/labels';
import { useScheduleDelete } from '../tickets/pendingDeletes';
import {
  useAddComment,
  useAddStep,
  useChangeStep,
  useMoveStep,
  useMoveTicket,
  useRemoveStep,
  useUpdateTicket,
  type StepChange,
  type Priority,
  type Ticket,
  type TicketChange,
  type TicketStatus,
} from '../tickets/queries';
import { movedToast } from './dragRules';
import { notUndone, undoBlock } from './lateUndo';
import {
  conflictFields,
  conflictValues,
  isLoaded,
  NO_RESOLUTION,
  type Resolved,
  type TicketConflict,
} from './conflict';

export interface TicketActions {
  busy: boolean;
  saving: boolean;
  saveFailed: boolean;
  // The error of the last change; a later success clears it.
  failure: unknown;
  // The last error, readable before the next render; a refusal keeps the earlier one.
  lastFailure: () => unknown;
  // A change that met a newer version and waits for the person's choice.
  choice: TicketConflict | null;
  // How the last choice ended; the editors of its fields drop or keep their drafts.
  resolved: Resolved;
  // Set when an action was refused because a choice is open.
  refused: boolean;
  // Opens the choice for a change that the saved value of a field changed under.
  conflict: (change: TicketChange) => void;
  // Writes the change of the choice again on the newest version.
  keepMine: () => Promise<boolean>;
  // Closes the choice; the editors show the saved values of its fields.
  loadCurrent: () => void;
  save: (change: TicketChange) => Promise<boolean>;
  move: (status: TicketStatus, acceptance?: string) => Promise<boolean>;
  setPriority: (priority: Priority) => Promise<boolean>;
  remove: () => Promise<boolean>;
  addStep: (text: string, detail?: string) => Promise<boolean>;
  changeStep: (id: string, change: StepChange) => Promise<boolean>;
  removeStep: (id: string, expectText: string) => Promise<boolean>;
  moveStep: (id: string, to: number, expectText: string) => Promise<boolean>;
  comment: (body: string) => Promise<boolean>;
}

// Every change of an open ticket, based on the version of the last read.
// Without `choices` a newer version fails the change, as no view shows the choice.
export function useTicketActions(
  ticket: Ticket,
  pendingSaveRef: RefObject<Promise<boolean> | null>,
  choices = true,
): TicketActions {
  const queryClient = useQueryClient();
  const update = useUpdateTicket();
  const moveTicket = useMoveTicket();
  const schedule = useScheduleDelete();
  const add = useAddStep();
  const change = useChangeStep();
  const removeOne = useRemoveStep();
  const moveOne = useMoveStep();
  const addComment = useAddComment();
  const toast = useToast();
  // Undo runs the newest actions, which hold the version after the change.
  const latest = useRef<TicketActions | null>(null);
  const [failed, setFailed] = useState<{ error: unknown } | null>(null);
  const lastFailure = useRef<unknown>(null);
  const [choice, setChoice] = useState<TicketConflict | null>(null);
  const [resolved, setResolved] = useState(NO_RESOLUTION);
  const [refused, setRefused] = useState(false);
  const { key, version } = ticket;
  const saving = [update, moveTicket, add, change, removeOne, moveOne, addComment].some(
    (mutation) => mutation.isPending,
  );

  async function undo(work: (now: TicketActions) => Promise<boolean>) {
    const now = latest.current;
    const undone = now !== null && (await work(now));
    if (!undone) toast({ message: `Could not undo the change of ${key}.`, tone: 'danger' });
  }

  // A move is undone only if no run took the ticket since.
  async function undoMove(previous: TicketStatus) {
    const block = await undoBlock(queryClient, key);
    if (block !== null) toast({ message: notUndone(key, block) });
    else await undo((now) => now.move(previous));
  }

  function openChoice(next: TicketConflict | null) {
    setChoice(next);
    setRefused(false);
  }

  // A refusal of a version-checked change opens `conflict`, when given, instead of failing.
  async function run(work: () => Promise<unknown>, conflict?: TicketConflict): Promise<boolean> {
    setFailed(null);
    lastFailure.current = null;
    try {
      await work();
      return true;
    } catch (error) {
      lastFailure.current = error;
      if (choices && conflict !== undefined && isVersionConflict(error)) openChoice(conflict);
      else setFailed({ error });
      return false;
    }
  }

  // The change goes out on `at`; the outside click waits for it.
  function saveAt(fields: TicketChange, at: number): Promise<boolean> {
    const save = run(() => update.mutateAsync({ key, version: at, change: fields }), {
      kind: 'save',
      change: fields,
      version: at,
    });
    pendingSaveRef.current = save;
    void save.then(() => {
      if (pendingSaveRef.current === save) pendingSaveRef.current = null;
    });
    return save;
  }

  async function moveAt(status: TicketStatus, acceptance: string | undefined, at: number) {
    const previous = ticket.status;
    const optional = acceptance === undefined ? {} : { acceptance };
    const moved = await run(
      () => moveTicket.mutateAsync({ key, version: at, status, ...optional }),
      { kind: 'move', status, ...optional, version: at },
    );
    if (moved) {
      const { message, undo: undoable } = movedToast(key, status, previous);
      toast({
        message,
        ...(undoable ? { action: { label: 'Undo', onAction: () => void undoMove(previous) } } : {}),
      });
    }
    return moved;
  }

  // While a choice is open every other change is refused.
  function refusing(): boolean {
    if (choice !== null) setRefused(true);
    return choice !== null;
  }

  function settle(settled: TicketConflict, outcome: Resolved['outcome']) {
    openChoice(null);
    setResolved((before) => ({
      epoch: before.epoch + 1,
      fields: conflictFields(settled),
      outcome,
      kept: outcome === 'kept' ? conflictValues(settled) : {},
    }));
  }

  const actions: TicketActions = {
    busy: saving || choice !== null,
    saving,
    saveFailed: failed !== null,
    failure: failed?.error ?? null,
    lastFailure: () => lastFailure.current,
    choice,
    resolved,
    refused: refused && choice !== null,
    conflict(fields) {
      if (choice !== null) setRefused(true);
      else openChoice({ kind: 'save', change: fields, version: null });
    },
    async keepMine() {
      if (choice === null || !isLoaded(choice, version)) return false;
      const kept =
        choice.kind === 'save'
          ? await saveAt(choice.change, version)
          : await moveAt(choice.status, choice.acceptance, version);
      if (kept) settle(choice, 'kept');
      return kept;
    },
    loadCurrent() {
      if (choice !== null) settle(choice, 'reloaded');
    },
    async save(fields) {
      return !refusing() && (await saveAt(fields, version));
    },
    async move(status, acceptance) {
      return !refusing() && (await moveAt(status, acceptance, version));
    },
    async setPriority(priority) {
      if (refusing()) return false;
      const previous = ticket.priority;
      const saved = await saveAt({ priority }, version);
      if (saved) {
        toast({
          message: `${key} priority set to ${PRIORITY_LABELS[priority]}`,
          action: { label: 'Undo', onAction: () => void undo((now) => now.setPriority(previous)) },
        });
      }
      return saved;
    },
    remove() {
      if (refusing()) return Promise.resolve(false);
      schedule([{ key, version }], `${key} deleted`);
      return Promise.resolve(true);
    },
    async addStep(text, detail) {
      return (
        !refusing() &&
        (await run(() =>
          add.mutateAsync({ key, text, ...(detail === undefined ? {} : { detail }) }),
        ))
      );
    },
    async changeStep(id, fields) {
      return !refusing() && (await run(() => change.mutateAsync({ key, id, change: fields })));
    },
    async removeStep(id, expectText) {
      return !refusing() && (await run(() => removeOne.mutateAsync({ key, id, expectText })));
    },
    async moveStep(id, to, expectText) {
      return !refusing() && (await run(() => moveOne.mutateAsync({ key, id, to, expectText })));
    },
    async comment(body) {
      return !refusing() && (await run(() => addComment.mutateAsync({ key, body })));
    },
  };
  useEffect(() => {
    latest.current = actions;
  });
  return actions;
}
