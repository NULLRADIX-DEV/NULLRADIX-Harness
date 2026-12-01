import { useState, type RefObject } from 'react';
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
  type Ticket,
  type TicketChange,
  type TicketStatus,
} from '../tickets/queries';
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
  const update = useUpdateTicket();
  const moveTicket = useMoveTicket();
  const deleteTicket = useDeleteTicket();
  const add = useAddStep();
  const change = useChangeStep();
  const removeOne = useRemoveStep();
  const moveOne = useMoveStep();
  const addComment = useAddComment();
  const [failed, setFailed] = useState<{ error: unknown; saving: boolean } | null>(null);
  const { key, version } = ticket;
  const saving = [update, moveTicket, add, change, removeOne, moveOne, addComment].some(
    (mutation) => mutation.isPending,
  );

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

  return {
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
    move: (status, acceptance) =>
      run(() =>
        moveTicket.mutateAsync({
          key,
          version,
          status,
          ...(acceptance === undefined ? {} : { acceptance }),
        }),
      ),
    remove: () => run(() => deleteTicket.mutateAsync({ key, version }), false),
    addStep: (text, detail) =>
      run(() => add.mutateAsync({ key, text, ...(detail === undefined ? {} : { detail }) })),
    changeStep: (id, fields) => run(() => change.mutateAsync({ key, id, change: fields })),
    removeStep: (id, expectText) => run(() => removeOne.mutateAsync({ key, id, expectText })),
    moveStep: (id, to, expectText) => run(() => moveOne.mutateAsync({ key, id, to, expectText })),
    comment: (body) => run(() => addComment.mutateAsync({ key, body })),
  };
}
