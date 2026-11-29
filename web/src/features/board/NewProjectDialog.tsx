import { useId, useState, type SubmitEvent } from 'react';
import { Button } from '../../shared/ui/Button';
import { FormError } from '../../shared/ui/FormError';
import { KEY_MAX_LENGTH, KEY_PATTERN, NAME_MAX_LENGTH } from '../projects/limits';
import { useCreateProject, type Project } from '../projects/queries';
import { projectFormProblem, projectKeyProblem, projectNameProblem } from './boardMessages';
import { Modal } from './Modal';

// A project of its own; the boards follow.
export function NewProjectDialog({
  onClose,
  onCreated,
}: {
  onClose: () => void;
  onCreated: (project: Project) => void;
}) {
  const create = useCreateProject();
  const [key, setKey] = useState('');
  const [name, setName] = useState('');
  const titleId = useId();
  const hintId = useId();
  const ready = KEY_PATTERN.test(key) && name.trim() !== '';

  function submit(event: SubmitEvent<HTMLFormElement>) {
    event.preventDefault();
    if (!ready || create.isPending) return;
    create.mutate({ key, name }, { onSuccess: onCreated });
  }

  return (
    <Modal labelledBy={titleId} className="panel db-dialog" onSubmit={submit} onEscape={onClose}>
      <h2 id={titleId}>New project</h2>
      <label className="field">
        <span>Project key</span>
        <input
          className="mono"
          value={key}
          maxLength={KEY_MAX_LENGTH}
          autoComplete="off"
          spellCheck={false}
          aria-describedby={hintId}
          onChange={(event) => {
            setKey(event.target.value.toUpperCase());
          }}
        />
      </label>
      <p id={hintId} className="field-hint muted">
        2 to 6 characters, a letter first, then letters or digits. Ticket keys start with it.
      </p>
      <FormError message={projectKeyProblem(create.error)} />
      <label className="field">
        <span>Project name</span>
        <input
          value={name}
          maxLength={NAME_MAX_LENGTH}
          autoComplete="off"
          onChange={(event) => {
            setName(event.target.value);
          }}
        />
      </label>
      <FormError message={projectNameProblem(create.error)} />
      <FormError message={projectFormProblem(create.error)} />
      <div className="actions">
        <Button type="submit" variant="primary" disabled={!ready || create.isPending}>
          Create project
        </Button>
        <Button type="button" disabled={create.isPending} onClick={onClose}>
          Cancel
        </Button>
      </div>
    </Modal>
  );
}
