import { useQuery } from '@tanstack/react-query';
import { useId, useState, type SubmitEvent } from 'react';
import { Button } from '../../shared/ui/Button';
import { FormError } from '../../shared/ui/FormError';
import { useCreateBoard } from '../boards/manage';
import type { Board } from '../boards/queries';
import { KEY_MAX_LENGTH, KEY_PATTERN, NAME_MAX_LENGTH } from '../projects/limits';
import { projectsQuery, useCreateProject } from '../projects/queries';
import {
  BOARD_NAME_MAX_LENGTH,
  boardNameProblem,
  createBoardProblem,
  projectKeyProblem,
  projectNameProblem,
} from './boardMessages';
import { Modal } from './Modal';

// Project choice for a project made together with the board.
export const NEW_PROJECT = 'new-project';

// New board in a project; the project is made in the same step when there is none to pick.
export function NewBoardDialog({
  currentProjectId,
  onClose,
  onCreated,
}: {
  currentProjectId: string | null;
  onClose: () => void;
  onCreated: (board: Board) => void;
}) {
  const projects = useQuery(projectsQuery());
  const createProject = useCreateProject();
  const createBoard = useCreateBoard();
  const [chosen, setChosen] = useState<string | null>(null);
  const [projectKey, setProjectKey] = useState('');
  const [projectName, setProjectName] = useState('');
  const [name, setName] = useState('');
  const titleId = useId();
  const hintId = useId();

  const known = projects.data ?? [];
  const fallback = known.find((project) => project.id === currentProjectId) ?? known[0];
  const choice = chosen ?? fallback?.id ?? NEW_PROJECT;
  // with the list unknown there is nothing to ask yet
  const loaded = projects.isSuccess;
  const makesProject = choice === NEW_PROJECT;
  const busy = createProject.isPending || createBoard.isPending;
  const ready =
    loaded &&
    name.trim() !== '' &&
    (!makesProject || (KEY_PATTERN.test(projectKey) && projectName.trim() !== ''));
  const projectError = makesProject ? createProject.error : null;

  async function create() {
    let projectId = choice;
    if (makesProject) {
      const project = await createProject.mutateAsync({ key: projectKey, name: projectName });
      // a refused board must not make the project a second time on the next try
      setChosen(project.id);
      projectId = project.id;
    }
    onCreated(await createBoard.mutateAsync({ projectId, name }));
  }

  function submit(event: SubmitEvent<HTMLFormElement>) {
    event.preventDefault();
    if (!ready || busy) return;
    // a refusal shows through the state of the two mutations
    create().catch(() => undefined);
  }

  return (
    <Modal labelledBy={titleId} className="panel db-dialog" onSubmit={submit} onEscape={onClose}>
      <h2 id={titleId}>New board</h2>
      {projects.isPending && <p className="muted">Loading the projects...</p>}
      {projects.isError && <p className="form-error">Could not load the projects.</p>}
      {loaded && (
        <>
          <label className="field">
            <span>Project</span>
            <select
              value={choice}
              disabled={busy}
              onChange={(event) => {
                setChosen(event.target.value);
              }}
            >
              {known.map((project) => (
                <option key={project.id} value={project.id}>
                  {project.key} - {project.name}
                </option>
              ))}
              <option value={NEW_PROJECT}>New project...</option>
            </select>
          </label>
          {makesProject && (
            <>
              <label className="field">
                <span>Project key</span>
                <input
                  className="mono"
                  value={projectKey}
                  maxLength={KEY_MAX_LENGTH}
                  autoComplete="off"
                  spellCheck={false}
                  autoFocus
                  aria-describedby={hintId}
                  onChange={(event) => {
                    setProjectKey(event.target.value.toUpperCase());
                  }}
                />
              </label>
              <p id={hintId} className="field-hint muted">
                2 to 6 characters, a letter first, then letters or digits. Ticket keys start with
                it.
              </p>
              <FormError message={projectKeyProblem(projectError)} />
              <label className="field">
                <span>Project name</span>
                <input
                  value={projectName}
                  maxLength={NAME_MAX_LENGTH}
                  autoComplete="off"
                  onChange={(event) => {
                    setProjectName(event.target.value);
                  }}
                />
              </label>
              <FormError message={projectNameProblem(projectError)} />
            </>
          )}
          <label className="field">
            <span>Board name</span>
            <input
              value={name}
              maxLength={BOARD_NAME_MAX_LENGTH}
              autoComplete="off"
              autoFocus={!makesProject}
              onChange={(event) => {
                setName(event.target.value);
              }}
            />
          </label>
        </>
      )}
      <FormError message={boardNameProblem(createBoard.error)} />
      <FormError message={createBoardProblem(projectError ?? createBoard.error)} />
      <div className="actions">
        <Button type="submit" variant="primary" disabled={!ready || busy}>
          Create board
        </Button>
        <Button type="button" disabled={busy} onClick={onClose}>
          Cancel
        </Button>
      </div>
    </Modal>
  );
}
