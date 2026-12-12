import { useId, useState, type SubmitEvent } from 'react';
import { hasUnplacedProblem } from '../../shared/api/fieldErrors';
import { Button } from '../../shared/ui/Button';
import { Dialog } from '../../shared/ui/Dialog';
import { DiscardPrompt } from '../../shared/ui/DiscardPrompt';
import { FormError } from '../../shared/ui/FormError';
import { EMPTY_DRAFT, createInput, type MemoryDraft } from './draft';
import { FIELD_NAMES, MemoryFields } from './MemoryFields';
import { memoryProblem } from './messages';
import { useCreateMemory, type Memory } from './queries';

// A new entry written by the person; it is active at once.
export function CreateMemoryDialog({
  initial,
  onClose,
  onCreated,
}: {
  // the scope of the area the person is in
  initial: Partial<MemoryDraft>;
  onClose: () => void;
  onCreated: (memory: Memory) => void;
}) {
  const titleId = useId();
  const [draft, setDraft] = useState<MemoryDraft>({ ...EMPTY_DRAFT, ...initial });
  const [asking, setAsking] = useState(false);
  const create = useCreateMemory();
  const dirty = [
    draft.title,
    draft.body,
    draft.tags,
    draft.description,
    draft.why,
    draft.howToApply,
  ].some((text) => text.trim() !== '');
  const unplaced = hasUnplacedProblem(create.error, FIELD_NAMES);

  function submit(event: SubmitEvent<HTMLFormElement>) {
    event.preventDefault();
    if (draft.title.trim() === '' || create.isPending) return;
    create.mutate(createInput(draft), { onSuccess: onCreated });
  }

  function cancel() {
    if (create.isPending) return;
    if (dirty) setAsking(true);
    else onClose();
  }

  return (
    <Dialog
      labelledBy={titleId}
      size="lg"
      onSubmit={submit}
      onBackdrop={cancel}
      onEscape={() => {
        if (asking) setAsking(false);
        else cancel();
      }}
    >
      <h2 id={titleId}>New memory entry</h2>
      <p className="muted">Active entries go into the prompts of the runs in their scope.</p>
      <MemoryFields
        draft={draft}
        problem={create.error}
        onChange={(change) => {
          setDraft((previous) => ({ ...previous, ...change }));
        }}
      />
      {unplaced && (
        <FormError message={memoryProblem(create.error, 'Could not create the entry.')} />
      )}
      {asking ? (
        <DiscardPrompt
          onDiscard={onClose}
          onKeep={() => {
            setAsking(false);
          }}
        />
      ) : (
        <div className="actions">
          <Button
            type="submit"
            variant="primary"
            disabled={create.isPending || draft.title.trim() === ''}
          >
            Create
          </Button>
          <Button type="button" disabled={create.isPending} onClick={cancel}>
            Cancel
          </Button>
        </div>
      )}
    </Dialog>
  );
}
