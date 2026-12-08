import { useQuery, useQueryClient } from '@tanstack/react-query';
import { useState } from 'react';
import { problemMessage } from '../../shared/api/problemMessage';
import { Alert } from '../../shared/ui/Alert';
import { Badge } from '../../shared/ui/Badge';
import { Button } from '../../shared/ui/Button';
import { EmptyState } from '../../shared/ui/EmptyState';
import { FormError } from '../../shared/ui/FormError';
import { IconButton } from '../../shared/ui/IconButton';
import { Panel } from '../../shared/ui/Panel';
import { Select } from '../../shared/ui/Select';
import { Skeleton, SkeletonGroup } from '../../shared/ui/Skeleton';
import { useToast } from '../../shared/ui/Toast';
import { projectsQuery, type Project } from '../projects/queries';
import { FormDialog } from '../settings/FormDialog';
import '../settings/listRows.css';
import { useSectionLabel } from '../settings/sectionContext';
import { PRIORITY_LABELS, PRIORITY_TONE } from '../tickets/labels';
import { ConflictNotice, isConflict } from './ConflictNotice';
import {
  TEMPLATE_LABEL,
  TEMPLATE_NEW,
  TEMPLATE_PROJECT,
  TEMPLATE_RESTORE,
  TEMPLATES_MAX,
} from './labels';
import { TemplateDialog } from './TemplateDialog';
import {
  ticketTemplatesQuery,
  usePutTicketTemplates,
  useRestoreTicketTemplates,
  type TicketTemplate,
} from './queries';

const BUILTIN_NOTE = 'Built-in templates; your first change saves them for this project.';
const AT_MAX = `At most ${String(TEMPLATES_MAX)} templates per project.`;

function RestoreDialog({
  project,
  version,
  onClose,
}: {
  project: Project;
  version: number;
  onClose: () => void;
}) {
  const restore = useRestoreTicketTemplates();
  const templates = useQuery(ticketTemplatesQuery(project.id));
  return (
    <FormDialog
      title={TEMPLATE_RESTORE}
      hint={`The templates of ${project.key} are replaced by Bug, Feature and Refactor.`}
      submitLabel="Restore"
      danger
      ready
      pending={restore.isPending}
      onSubmit={() => {
        restore.mutate({ projectId: project.id, version }, { onSuccess: onClose });
      }}
      onClose={onClose}
    >
      {isConflict(restore.error) ? (
        <ConflictNotice
          onLoad={() => {
            restore.reset();
            void templates.refetch();
            onClose();
          }}
        />
      ) : (
        <FormError
          message={problemMessage(restore.error, {}, 'Could not restore the templates.')}
        />
      )}
    </FormDialog>
  );
}

function TemplateRow({
  template,
  first,
  last,
  busy,
  onEdit,
  onMove,
  onDelete,
}: {
  template: TicketTemplate;
  first: boolean;
  last: boolean;
  busy: boolean;
  onEdit: () => void;
  onMove: (by: -1 | 1) => void;
  onDelete: () => void;
}) {
  const { name, labels } = template;
  const priority = template.priority ?? null;
  return (
    <li className="record-row">
      <div className="record-line">
        <strong className="record-title">{name}</strong>
        <span className="record-meta">
          {priority !== null && (
            <Badge size="sm" tone={PRIORITY_TONE[priority]}>
              {PRIORITY_LABELS[priority]}
            </Badge>
          )}
          {labels.map((label) => (
            <Badge key={label} size="sm">
              {label}
            </Badge>
          ))}
        </span>
        <span className="record-actions">
          <IconButton
            icon="edit"
            variant="ghost"
            aria-haspopup="dialog"
            label={`Edit ${name}`}
            disabled={busy}
            onClick={onEdit}
          />
          <IconButton
            icon="up"
            variant="ghost"
            label={`Move ${name} up`}
            disabled={busy || first}
            onClick={() => {
              onMove(-1);
            }}
          />
          <IconButton
            icon="down"
            variant="ghost"
            label={`Move ${name} down`}
            disabled={busy || last}
            onClick={() => {
              onMove(1);
            }}
          />
          <IconButton
            icon="remove"
            variant="ghost"
            label={`Delete ${name}`}
            disabled={busy}
            onClick={onDelete}
          />
        </span>
      </div>
    </li>
  );
}

function TemplateList({ project }: { project: Project }) {
  const query = useQuery(ticketTemplatesQuery(project.id));
  const queryClient = useQueryClient();
  const toast = useToast();
  const put = usePutTicketTemplates();
  const [editing, setEditing] = useState<TicketTemplate | null>(null);
  const [restoring, setRestoring] = useState(false);

  if (query.isPending) {
    return (
      <SkeletonGroup label="templates" className="skeleton-stack">
        <Skeleton variant="block" height="56px" />
        <Skeleton variant="block" height="56px" />
      </SkeletonGroup>
    );
  }
  if (query.isError) {
    return (
      <Alert
        tone="danger"
        title="Could not load the templates."
        onRetry={() => {
          void query.refetch();
        }}
      />
    );
  }
  const { items, version } = query.data;

  function save(next: TicketTemplate[], onSaved?: (version: number) => void) {
    put.mutate(
      { projectId: project.id, version, items: next },
      {
        ...(onSaved && {
          onSuccess: (saved) => {
            onSaved(saved.version);
          },
        }),
      },
    );
  }

  // The list as it is then, with the version the delete answered.
  function undo(template: TicketTemplate, index: number, answered: number) {
    const current = queryClient.getQueryData(ticketTemplatesQuery(project.id).queryKey);
    const next = [...(current?.items ?? [])];
    next.splice(Math.min(index, next.length), 0, template);
    put.mutate({ projectId: project.id, version: answered, items: next });
  }

  function move(index: number, by: -1 | 1) {
    const next = [...items];
    const [moved] = next.splice(index, 1);
    if (moved === undefined) return;
    next.splice(index + by, 0, moved);
    save(next);
  }

  function remove(index: number) {
    const gone = items[index];
    if (gone === undefined) return;
    save(
      items.filter((_, at) => at !== index),
      (answered) => {
        toast({
          message: `${gone.name} deleted`,
          action: {
            label: 'Undo',
            onAction: () => {
              undo(gone, index, answered);
            },
          },
        });
      },
    );
  }

  return (
    <>
      {version === 0 && <p className="muted">{BUILTIN_NOTE}</p>}
      {items.length === 0 ? (
        <EmptyState
          title="No templates."
          hint="New tickets of this project start without a template."
        />
      ) : (
        <ul className="record-list" aria-label={`Templates of ${project.key}`}>
          {items.map((template, index) => (
            <TemplateRow
              key={template.name}
              template={template}
              first={index === 0}
              last={index === items.length - 1}
              busy={put.isPending}
              onEdit={() => {
                setEditing(template);
              }}
              onMove={(by) => {
                move(index, by);
              }}
              onDelete={() => {
                remove(index);
              }}
            />
          ))}
        </ul>
      )}
      {isConflict(put.error) ? (
        <ConflictNotice
          onLoad={() => {
            put.reset();
            void query.refetch();
          }}
        />
      ) : (
        <FormError message={problemMessage(put.error, {}, 'Could not save the templates.')} />
      )}
      {version > 0 && (
        <div className="actions">
          <Button
            type="button"
            variant="ghost"
            className="small"
            aria-haspopup="dialog"
            onClick={() => {
              setRestoring(true);
            }}
          >
            {TEMPLATE_RESTORE}
          </Button>
        </div>
      )}
      {editing !== null && (
        <TemplateDialog
          projectId={project.id}
          original={editing}
          onClose={() => {
            setEditing(null);
          }}
        />
      )}
      {restoring && (
        <RestoreDialog
          project={project}
          version={version}
          onClose={() => {
            setRestoring(false);
          }}
        />
      )}
    </>
  );
}

function Body({ projects }: { projects: Project[] }) {
  const [chosen, setChosen] = useState<string | null>(null);
  const [creating, setCreating] = useState(false);
  const ordered = [...projects].sort((a, b) => a.key.localeCompare(b.key));
  const project = ordered.find((each) => each.id === chosen) ?? ordered[0];
  const templates = useQuery({
    ...ticketTemplatesQuery(project?.id ?? ''),
    enabled: project !== undefined,
  });
  if (project === undefined) return null;
  const full = (templates.data?.items.length ?? 0) >= TEMPLATES_MAX;

  return (
    <>
      <div className="settings-card-head">
        <label className="field">
          <span id="template-project">{TEMPLATE_PROJECT}</span>
          <Select
            aria-labelledby="template-project"
            value={project.id}
            options={ordered.map((each) => ({
              value: each.id,
              label: `${each.key} - ${each.name}`,
            }))}
            onChange={setChosen}
          />
        </label>
        <IconButton
          icon="add"
          variant="primary"
          aria-haspopup="dialog"
          label={full ? `New template. ${AT_MAX}` : TEMPLATE_NEW}
          disabled={templates.data === undefined || full}
          onClick={() => {
            setCreating(true);
          }}
        />
      </div>
      <TemplateList key={project.id} project={project} />
      {creating && (
        <TemplateDialog
          projectId={project.id}
          original={null}
          onClose={() => {
            setCreating(false);
          }}
        />
      )}
    </>
  );
}

export function TemplatesSection() {
  const projects = useQuery(projectsQuery());
  const label = useSectionLabel(TEMPLATE_LABEL);
  return (
    <Panel as="section" className="panel page-section settings-card" {...label}>
      <p className="muted">
        A template prefills the description, acceptance, labels and priority of a new ticket.
      </p>
      {projects.isPending && (
        <SkeletonGroup label="projects" className="skeleton-stack">
          <Skeleton variant="block" height="56px" />
        </SkeletonGroup>
      )}
      {projects.isError && (
        <Alert
          tone="danger"
          title="Could not load the projects."
          onRetry={() => {
            void projects.refetch();
          }}
        />
      )}
      {projects.data?.length === 0 && <EmptyState title="Add a project first." />}
      {projects.data && projects.data.length > 0 && <Body projects={projects.data} />}
    </Panel>
  );
}
