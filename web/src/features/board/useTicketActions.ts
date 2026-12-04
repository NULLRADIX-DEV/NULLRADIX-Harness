import { useQueryClient } from '@tanstack/react-query';
import { useEffect, useRef, useState, type RefObject } from 'react';
import { useToast } from '../../shared/ui/Toast';
import { PRIORITY_LABELS } from '../tickets/labels';
import {
  useAddComment,
  useAddStep,
  useChangeStep,
  useDeleteTicket,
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
import { FieldConflict } from './messages';

export interface TicketActions {
  busy: boolean;
  saving: boolean;
  saveFailed: boolean;
  // The error of the last change; a later success clears it.
  failure: unknown;
  // Reports a field whose saved value changed while the user typed over it.
  conflict: (label: string) => void;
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
export function useTicketActions(
  ticket: Ticket,
  pendingSaveRef: RefObject<Promise<boolean> | null>,
): TicketActions {
  const queryClient = useQueryClient();
  const update = useUpdateTicket();
  const moveTicket = useMoveTicket();
  const deleteTicket = useDeleteTicket();
  const add = useAddStep();
  const change = useChangeStep();
  const removeOne = useRemoveStep();
  const moveOne = useMoveStep();
  const addComment = useAddComment();
  const toast = useToast();
  // Undo runs the newest actions, which hold the version after the change.
  const latest = useRef<TicketActions | null>(null);
  const [failed, setFailed] = useState<{ error: unknown; saving: boolean } | null>(null);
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

  async function run(work: () => Promise<unknown>, saving = true): Promise<boolean> {
    setFailed(null);
    try {
      await work();
      return true;
    } catch (error) {
      setFailed({ error, saving });
      return false;
    }
  }

  const actions: TicketActions = {
    busy: saving || deleteTicket.isPending,
    saving,
    saveFailed: failed?.saving ?? false,
    failure: failed?.error ?? null,
    conflict: (label) => {
      setFailed({ error: new FieldConflict(label), saving: true });
    },
    save(fields) {
      const save = run(() => update.mutateAsync({ key, version, change: fields }));
      pendingSaveRef.current = save;
      void save.then(() => {
        if (pendingSaveRef.current === save) pendingSaveRef.current = null;
      });
      return save;
    },
    async move(status, acceptance) {
      const previous = ticket.status;
      const moved = await run(() =>
        moveTicket.mutateAsync({
          key,
          version,
          status,
          ...(acceptance === undefined ? {} : { acceptance }),
        }),
      );
      if (moved) {
        const { message, undo: undoable } = movedToast(key, status, previous);
        toast({
          message,
          ...(undoable
            ? { action: { label: 'Undo', onAction: () => void undoMove(previous) } }
            : {}),
        });
      }
      return moved;
    },
    async setPriority(priority) {
      const previous = ticket.priority;
      const saved = await actions.save({ priority });
      if (saved) {
        toast({
          message: `${key} priority set to ${PRIORITY_LABELS[priority]}`,
          action: { label: 'Undo', onAction: () => void undo((now) => now.setPriority(previous)) },
        });
      }
      return saved;
    },
    async remove() {
      const removed = await run(() => deleteTicket.mutateAsync({ key, version }), false);
      if (removed) toast({ message: `${key} deleted` });
      return removed;
    },
    addStep: (text, detail) =>
      run(() => add.mutateAsync({ key, text, ...(detail === undefined ? {} : { detail }) })),
    changeStep: (id, fields) => run(() => change.mutateAsync({ key, id, change: fields })),
    removeStep: (id, expectText) => run(() => removeOne.mutateAsync({ key, id, expectText })),
    moveStep: (id, to, expectText) => run(() => moveOne.mutateAsync({ key, id, to, expectText })),
    comment: (body) => run(() => addComment.mutateAsync({ key, body })),
  };
  useEffect(() => {
    latest.current = actions;
  });
  return actions;
}
