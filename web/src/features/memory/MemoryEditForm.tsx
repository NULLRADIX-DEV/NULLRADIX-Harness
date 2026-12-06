import { useState, type SubmitEvent } from 'react';
import { isVersionConflict } from '../../shared/api/errors';
import { hasUnplacedProblem } from '../../shared/api/fieldErrors';
import { Button } from '../../shared/ui/Button';
import { FormError } from '../../shared/ui/FormError';
import { draftOf, patchOf, type MemoryDraft } from './draft';
import { FIELD_NAMES, MemoryFields } from './MemoryFields';
import { memoryProblem } from './messages';
import { useUpdateMemory, type Memory } from './queries';

// Edits an entry at the version the form was opened on; a newer version asks to reload.
export function MemoryEditForm({ memory, onDone }: { memory: Memory; onDone: () => void }) {
  const [opened, setOpened] = useState(() => ({
    version: memory.version,
    draft: draftOf(memory),
  }));
  const [draft, setDraft] = useState<MemoryDraft>(opened.draft);
  const update = useUpdateMemory();
  const conflict = isVersionConflict(update.error);
  const loaded = memory.version !== opened.version;
  const unplaced = !conflict && hasUnplacedProblem(update.error, FIELD_NAMES);

  function submit(event: SubmitEvent<HTMLFormElement>) {
    event.preventDefault();
    if (draft.title.trim() === '' || update.isPending || conflict) return;
    const patch = patchOf(opened.draft, draft);
    if (Object.keys(patch).length === 0) {
      onDone();
      return;
    }
    update.mutate({ id: memory.id, version: opened.version, patch }, { onSuccess: onDone });
  }

  // the newest version replaces the form, the unsaved edit is given up
  function reload() {
    const newest = { version: memory.version, draft: draftOf(memory) };
    setOpened(newest);
    setDraft(newest.draft);
    update.reset();
  }

  return (
    <form
      className="mem-edit"
      aria-label="Edit the entry"
      onSubmit={submit}
      onKeyDown={(event) => {
        // the page closes the entry on Escape, which would drop the unsaved edit
        if (event.key === 'Escape') event.stopPropagation();
      }}
    >
      <MemoryFields
        draft={draft}
        problem={update.error}
        onChange={(change) => {
          setDraft((previous) => ({ ...previous, ...change }));
        }}
      />
      {unplaced && <FormError message={memoryProblem(update.error, 'Could not save the entry.')} />}
      {conflict && (
        <div role="alert" className="mem-conflict">
          <p>This entry changed in the meantime. Your edit is not saved.</p>
          {!loaded && (
            <p className="muted" role="status">
              Waiting for the newer version...
            </p>
          )}
          <Button
            type="button"
            variant="primary"
            className="small"
            disabled={!loaded}
            onClick={reload}
          >
            Reload
          </Button>
        </div>
      )}
      <div className="actions">
        <Button
          type="submit"
          variant="primary"
          disabled={update.isPending || conflict || draft.title.trim() === ''}
        >
          Save
        </Button>
        <Button type="button" disabled={update.isPending} onClick={onDone}>
          Cancel
        </Button>
      </div>
    </form>
  );
}
