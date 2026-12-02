import { useId, useState, type SubmitEvent } from 'react';
import { Button } from '../../shared/ui/Button';
import { FormError } from '../../shared/ui/FormError';
import { KEY_PATTERN } from '../projects/limits';
import { ProjectKeyField, ProjectKeyHint, ProjectNameField } from '../projects/ProjectFields';
import { useCreateProject, type Project } from '../projects/queries';
import { projectFormProblem, projectKeyProblem, projectNameProblem } from './boardMessages';
import { Dialog } from '../../shared/ui/Dialog';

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
    <Dialog
      labelledBy={titleId}
      className="panel db-dialog"
      onSubmit={submit}
      onEscape={onClose}
      backdropDirty={key !== '' || name !== ''}
      backdropPending={create.isPending}
    >
      <h2 id={titleId}>New project</h2>
      <ProjectKeyField label="Project key" value={key} onChange={setKey} hintId={hintId} />
      <ProjectKeyHint id={hintId} />
      <FormError message={projectKeyProblem(create.error)} />
      <ProjectNameField label="Project name" value={name} onChange={setName} />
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
    </Dialog>
  );
}
