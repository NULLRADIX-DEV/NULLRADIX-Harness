import { useQuery } from '@tanstack/react-query';
import { Alert } from '../../shared/ui/Alert';
import { EmptyState } from '../../shared/ui/EmptyState';
import { Skeleton, SkeletonGroup } from '../../shared/ui/Skeleton';
import { PROJECT_LABEL } from './labels';
import { useSectionLabel } from '../settings/sectionContext';
import { useId, useState } from 'react';
import { problemMessage } from '../../shared/api/problemMessage';
import { FormError } from '../../shared/ui/FormError';
import {
  projectsQuery,
  useCreateProject,
  useDeleteProject,
  useRenameProject,
  useSetEstimateConfirm,
  type Project,
} from './queries';
import { IconButton } from '../../shared/ui/IconButton';
import { Switch } from '../../shared/ui/Switch';
import { Panel } from '../../shared/ui/Panel';
import { FormDialog } from '../settings/FormDialog';
import { useOpenedItem } from '../settings/openedItem';
import { NAME_MAX_LENGTH } from './limits';
import { ProjectKeyField, ProjectKeyHint, ProjectNameField } from './ProjectFields';
import '../settings/listRows.css';

export const CONFLICT_MESSAGE = 'This project changed in the meantime. The list is up to date now.';
export const GONE_MESSAGE = 'This project no longer exists.';

const MESSAGES = {
  'version-conflict': CONFLICT_MESSAGE,
  'project-not-found': GONE_MESSAGE,
  'project-has-boards': 'This project still has boards. Delete them first under Manage boards.',
};

function CreateProjectDialog({ onClose }: { onClose: () => void }) {
  const [key, setKey] = useState('');
  const [name, setName] = useState('');
  const create = useCreateProject();
  const hintId = useId();

  return (
    <FormDialog
      title={PROJECT_LABEL.create}
      submitLabel="Create project"
      ready={key !== '' && name.trim() !== ''}
      pending={create.isPending}
      dirty={key !== '' || name !== ''}
      onSubmit={() => {
        create.mutate({ key, name }, { onSuccess: onClose });
      }}
      onClose={onClose}
    >
      <div className="field-group">
        <ProjectKeyField
          label={PROJECT_LABEL.key}
          className="project-key-field"
          value={key}
          onChange={setKey}
          hintId={hintId}
        />
        <ProjectKeyHint id={hintId} />
      </div>
      <ProjectNameField label={PROJECT_LABEL.name} value={name} onChange={setName} />
      <FormError
        message={problemMessage(create.error, MESSAGES, 'Could not create the project.')}
      />
    </FormDialog>
  );
}

function RenameDialog({ project: latest, onClose }: { project: Project; onClose: () => void }) {
  const [project, refused] = useOpenedItem(latest);
  const [name, setName] = useState(project.name);
  const rename = useRenameProject();
  const trimmed = name.trim();

  return (
    <FormDialog
      title={`Rename ${project.key}`}
      submitLabel="Save"
      ready={trimmed !== '' && trimmed !== project.name}
      pending={rename.isPending}
      dirty={name !== project.name}
      onSubmit={() => {
        rename.mutate(
          { id: project.id, name, version: project.version },
          { onSuccess: onClose, onError: refused },
        );
      }}
      onClose={onClose}
    >
      <label className="field">
        <span>{PROJECT_LABEL.name}</span>
        <input
          value={name}
          maxLength={NAME_MAX_LENGTH}
          autoComplete="off"
          autoFocus
          onChange={(event) => {
            setName(event.target.value);
          }}
        />
      </label>
      <FormError
        message={problemMessage(rename.error, MESSAGES, 'Could not rename the project.')}
      />
    </FormDialog>
  );
}

function DeleteDialog({ project, onClose }: { project: Project; onClose: () => void }) {
  const remove = useDeleteProject();
  return (
    <FormDialog
      title={`Delete ${project.key}`}
      hint={
        <>
          Delete <strong>{project.name}</strong>? This cannot be undone.
        </>
      }
      submitLabel="Delete"
      danger
      ready
      pending={remove.isPending}
      onSubmit={() => {
        remove.mutate({ id: project.id, version: project.version }, { onSuccess: onClose });
      }}
      onClose={onClose}
    >
      <FormError
        message={problemMessage(remove.error, MESSAGES, 'Could not delete the project.')}
      />
    </FormDialog>
  );
}

// Whether a person confirms the estimate of a ticket before its build starts.
function EstimateConfirm({ project }: { project: Project }) {
  const hintId = useId();
  const save = useSetEstimateConfirm();
  return (
    <div className="project-estimate">
      <label className="option-row">
        <Switch
          checked={project.estimateConfirm}
          disabled={save.isPending}
          aria-label={`${PROJECT_LABEL.estimateConfirm} of ${project.key}`}
          aria-describedby={hintId}
          onChange={(estimateConfirm) => {
            save.mutate({ id: project.id, estimateConfirm, version: project.version });
          }}
        />
        <span>{PROJECT_LABEL.estimateConfirm}</span>
      </label>
      <p id={hintId} className="field-hint muted">
        A person confirms the estimate of a ticket before its build starts. Autopilot skips it.
      </p>
      <FormError message={problemMessage(save.error, MESSAGES, 'Could not save the setting.')} />
    </div>
  );
}

function ProjectRow({ project }: { project: Project }) {
  const [mode, setMode] = useState<'view' | 'rename' | 'delete'>('view');
  const back = () => {
    setMode('view');
  };
  return (
    <li className="project-row record-row">
      <div className="project-line record-line">
        <strong className="project-name record-title">{project.name}</strong>
        <span className="record-meta">
          <span className="project-key mono">{project.key}</span>
        </span>
        <span className="project-actions record-actions">
          <IconButton
            icon="edit"
            variant="ghost"
            aria-haspopup="dialog"
            label={`Rename ${project.key}`}
            onClick={() => {
              setMode('rename');
            }}
          />
          <IconButton
            icon="remove"
            variant="ghost"
            aria-haspopup="dialog"
            label={`Delete ${project.key}`}
            onClick={() => {
              setMode('delete');
            }}
          />
        </span>
      </div>
      <EstimateConfirm project={project} />
      {mode === 'rename' && <RenameDialog project={project} onClose={back} />}
      {mode === 'delete' && <DeleteDialog project={project} onClose={back} />}
    </li>
  );
}

function ProjectList() {
  const projects = useQuery(projectsQuery());
  const { status, data } = projects;
  if (status === 'pending') {
    return (
      <SkeletonGroup label="projects" className="skeleton-stack">
        <Skeleton variant="block" height="56px" />
        <Skeleton variant="block" height="56px" />
      </SkeletonGroup>
    );
  }
  if (status === 'error') {
    return (
      <Alert
        tone="danger"
        title="Could not load the projects."
        onRetry={() => {
          void projects.refetch();
        }}
      />
    );
  }
  if (data.length === 0) {
    return (
      <EmptyState title="No projects yet." hint="A project holds the boards of one codebase." />
    );
  }
  return (
    <ul className="project-list record-list" aria-label="Projects">
      {data.map((project) => (
        <ProjectRow key={project.id} project={project} />
      ))}
    </ul>
  );
}

export function ProjectsSection() {
  const label = useSectionLabel('Projects');
  const [creating, setCreating] = useState(false);
  return (
    <Panel as="section" className="panel page-section settings-card" {...label}>
      <div className="settings-card-head">
        <p className="muted">Each project has a key its ticket keys start with.</p>
        <IconButton
          icon="add"
          label={PROJECT_LABEL.create}
          variant="primary"
          aria-haspopup="dialog"
          onClick={() => {
            setCreating(true);
          }}
        />
      </div>
      <ProjectList />
      {creating && (
        <CreateProjectDialog
          onClose={() => {
            setCreating(false);
          }}
        />
      )}
    </Panel>
  );
}
