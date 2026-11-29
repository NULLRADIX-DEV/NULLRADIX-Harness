import { useQuery } from '@tanstack/react-query';
import { useId, useState } from 'react';
import { Button } from '../../shared/ui/Button';
import { boardsQuery, type Board } from '../boards/queries';
import { projectsQuery, type Project } from '../projects/queries';
import { BoardDialogs, type BoardDialogState } from './BoardDialogs';
import { Modal } from './Modal';
import { NewProjectDialog } from './NewProjectDialog';

function summary(boards: readonly Board[]): string {
  const open = boards.reduce((sum, board) => sum + board.openTickets, 0);
  return `${String(boards.length)} ${boards.length === 1 ? 'board' : 'boards'}, ${String(open)} open`;
}

function BoardRow({
  board,
  onChoose,
}: {
  board: Board;
  onChoose: (kind: 'rename' | 'repository' | 'delete') => void;
}) {
  return (
    <li className="db-manager-board">
      <div className="db-manager-line">
        <strong>{board.name}</strong>
        <span className="muted">
          {board.openTickets} open, {board.ownerName}
        </span>
        {typeof board.repositoryName === 'string' && (
          <span className="muted mono">{board.repositoryName}</span>
        )}
      </div>
      <div className="actions">
        <Button
          className="small"
          aria-label={`Rename ${board.name}`}
          onClick={() => {
            onChoose('rename');
          }}
        >
          Rename
        </Button>
        <Button
          className="small"
          aria-label={`Repository of ${board.name}`}
          onClick={() => {
            onChoose('repository');
          }}
        >
          Repository
        </Button>
        <Button
          className="small"
          variant="danger"
          aria-label={`Delete ${board.name}`}
          onClick={() => {
            onChoose('delete');
          }}
        >
          Delete
        </Button>
      </div>
    </li>
  );
}

function ProjectBlock({
  project,
  boards,
  open,
  onToggle,
  onNew,
  onChoose,
}: {
  project: Project;
  boards: readonly Board[];
  open: boolean;
  onToggle: () => void;
  onNew: () => void;
  onChoose: (board: Board, kind: 'rename' | 'repository' | 'delete') => void;
}) {
  const bodyId = useId();
  return (
    <section className="db-manager-project" aria-label={`Project ${project.key}`}>
      <div className="db-manager-line">
        <button
          type="button"
          className="btn ghost"
          aria-expanded={open}
          aria-controls={bodyId}
          onClick={onToggle}
        >
          <span className="mono">{project.key}</span> {project.name}
        </button>
        <span className="muted">{summary(boards)}</span>
        <Button className="small" aria-label={`New board in ${project.key}`} onClick={onNew}>
          New board
        </Button>
      </div>
      {open && (
        <div id={bodyId}>
          {boards.length === 0 && <p className="muted">No boards in this project yet.</p>}
          {boards.length > 0 && (
            <ul className="db-manager-boards" aria-label={`Boards of ${project.key}`}>
              {boards.map((board) => (
                <BoardRow
                  key={board.id}
                  board={board}
                  onChoose={(kind) => {
                    onChoose(board, kind);
                  }}
                />
              ))}
            </ul>
          )}
        </div>
      )}
    </section>
  );
}

// Every project with its boards in one place: make, rename, bind and delete without switching.
export function BoardManagerDialog({ onClose }: { onClose: () => void }) {
  const projects = useQuery(projectsQuery());
  const boards = useQuery(boardsQuery());
  const [dialog, setDialog] = useState<BoardDialogState | null>(null);
  const [adding, setAdding] = useState(false);
  const [message, setMessage] = useState<string | null>(null);
  // as in legacy only the first project starts open
  const [toggled, setToggled] = useState<Record<string, boolean>>({});
  const titleId = useId();
  const list = projects.data ?? [];

  return (
    <>
      <Modal
        labelledBy={titleId}
        className="panel db-modal"
        onEscape={onClose}
        onSubmit={(event) => {
          event.preventDefault();
        }}
      >
        <div className="db-manager-line">
          <h2 id={titleId}>Manage boards</h2>
          <Button
            onClick={() => {
              setMessage(null);
              setAdding(true);
            }}
          >
            New project
          </Button>
          <Button onClick={onClose}>Close</Button>
        </div>
        {message !== null && (
          <p className="banner info" role="status">
            {message}
          </p>
        )}
        {(projects.isPending || boards.isPending) && <p className="muted">Loading...</p>}
        {(projects.isError || boards.isError) && (
          <p className="form-error">Could not load the projects and boards.</p>
        )}
        {projects.isSuccess && list.length === 0 && (
          <p className="muted">No projects yet. Make the first with New project.</p>
        )}
        {list.map((project, index) => (
          <ProjectBlock
            key={project.id}
            project={project}
            boards={(boards.data ?? []).filter((board) => board.projectId === project.id)}
            open={toggled[project.id] ?? index === 0}
            onToggle={() => {
              setToggled({ ...toggled, [project.id]: !(toggled[project.id] ?? index === 0) });
            }}
            onNew={() => {
              setMessage(null);
              setDialog({ kind: 'new', projectId: project.id });
            }}
            onChoose={(board, kind) => {
              setMessage(null);
              setDialog({ kind, boardId: board.id });
            }}
          />
        ))}
      </Modal>
      <BoardDialogs
        state={dialog}
        boards={boards.data ?? []}
        onClose={() => {
          setDialog(null);
        }}
        onDone={setMessage}
      />
      {adding && (
        <NewProjectDialog
          onClose={() => {
            setAdding(false);
          }}
          onCreated={(project) => {
            setAdding(false);
            setToggled({ ...toggled, [project.id]: true });
            setMessage(`Project ${project.key} created.`);
          }}
        />
      )}
    </>
  );
}
