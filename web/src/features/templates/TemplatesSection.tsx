import { useQuery, useQueryClient } from '@tanstack/react-query';
import { useEffect, useRef, useState } from 'react';
import { isVersionConflict } from '../../shared/api/errors';
import { problemMessage } from '../../shared/api/problemMessage';
import { Alert } from '../../shared/ui/Alert';
import { Badge } from '../../shared/ui/Badge';
import { Button } from '../../shared/ui/Button';
import { ConflictChoice } from '../../shared/ui/ConflictChoice';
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
import {
  CONFLICT_MESSAGE,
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
  type TicketTemplates,
} from './queries';

const BUILTIN_NOTE = 'Built-in templates; your first change saves them for this project.';
const AT_MAX = `At most ${String(TEMPLATES_MAX)} templates per project.`;

// A save that met a newer list: nothing is retried until the person loads it.
function Conflict({ busy, onLoad }: { busy: boolean; onLoad: () => void }) {
  return (
    <ConflictChoice
      label="Save conflict"
      message={CONFLICT_MESSAGE}
      reloadLabel="Load current"
      busy={busy}
      loaded
      onReload={onLoad}
    />
  );
}

function RestoreDialog({
  project,
  version,
  onClose,
}: {
  project: Project;
  version: number;
  onClose: () => void;
}) {
  // the version the person saw when the question opened
  const [opened] = useState(version);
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
        restore.mutate({ projectId: project.id, version: opened }, { onSuccess: onClose });
      }}
      onClose={onClose}
    >
      {isVersionConflict(restore.error) ? (
        <Conflict
          busy={templates.isFetching}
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
  index,
  first,
  last,
  busy,
  onEdit,
  onMove,
  onDelete,
}: {
  template: TicketTemplate;
  index: number;
  first: boolean;
  last: boolean;
  busy: boolean;
  onEdit: () => void;
  onMove: (by: -1 | 1) => void;
  onDelete: () => void;
}) {
  const { name, labels } = template;
  const priority = template.priority ?? null;
  const at = String(index);
  // aria-disabled keeps the focus on the button while a save runs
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
            aria-disabled={busy}
            data-row={at}
            data-act="edit"
            onClick={() => {
              if (!busy) onEdit();
            }}
          />
          <IconButton
            icon="up"
            variant="ghost"
            label={`Move ${name} up`}
            disabled={first}
            aria-disabled={busy}
            data-row={at}
            data-act="up"
            onClick={() => {
              if (!busy) onMove(-1);
            }}
          />
          <IconButton
            icon="down"
            variant="ghost"
            label={`Move ${name} down`}
            disabled={last}
            aria-disabled={busy}
            data-row={at}
            data-act="down"
            onClick={() => {
              if (!busy) onMove(1);
            }}
          />
          <IconButton
            icon="remove"
            variant="ghost"
            label={`Delete ${name}`}
            aria-disabled={busy}
            data-row={at}
            data-act="remove"
            onClick={() => {
              if (!busy) onDelete();
            }}
          />
        </span>
      </div>
    </li>
  );
}

type Act = 'edit' | 'up' | 'down' | 'remove';

function TemplateList({ project }: { project: Project }) {
  const query = useQuery(ticketTemplatesQuery(project.id));
  const queryClient = useQueryClient();
  const toast = useToast();
  const put = usePutTicketTemplates();
  const undoPut = usePutTicketTemplates();
  const [editing, setEditing] = useState<{
    template: TicketTemplate;
    base: TicketTemplates;
  } | null>(null);
  const [restoring, setRestoring] = useState(false);
  const list = useRef<HTMLUListElement>(null);
  const focusNext = useRef<{ row: number; act: Act } | null>(null);

  // once the saved list is shown, the focus goes where the person works on
  useEffect(() => {
    const want = focusNext.current;
    if (want === null) return;
    focusNext.current = null;
    const find = (act: Act) =>
      list.current?.querySelector<HTMLElement>(
        `[data-row="${String(want.row)}"][data-act="${act}"]`,
      );
    const other = want.act === 'up' ? 'down' : 'up';
    const target = find(want.act);
    const usable = target && !target.hasAttribute('disabled') ? target : find(other);
    (usable ?? document.querySelector<HTMLElement>('[data-new-template]'))?.focus();
  }, [query.data]);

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

  function save(
    next: TicketTemplate[],
    focus: { row: number; act: Act } | null,
    onSaved?: (version: number) => void,
  ) {
    focusNext.current = focus;
    put.mutate(
      { projectId: project.id, version, items: next },
      {
        onError: () => {
          focusNext.current = null;
        },
        ...(onSaved && {
          onSuccess: (saved) => {
            onSaved(saved.version);
          },
        }),
      },
    );
  }

  // The list as the daemon has it now, with the version the delete answered.
  async function undo(template: TicketTemplate, index: number, answered: number) {
    try {
      const current = await queryClient.query({
        ...ticketTemplatesQuery(project.id),
        staleTime: 0,
      });
      const next = [...current.items];
      next.splice(Math.min(index, next.length), 0, template);
      await undoPut.mutateAsync({ projectId: project.id, version: answered, items: next });
    } catch (error) {
      const message = isVersionConflict(error)
        ? `${CONFLICT_MESSAGE} ${template.name} was not restored.`
        : (problemMessage(error, {}, `Could not restore ${template.name}.`) ??
          `Could not restore ${template.name}.`);
      toast({ message, tone: 'danger' });
    }
  }

  function move(index: number, by: -1 | 1) {
    const next = [...items];
    const [moved] = next.splice(index, 1);
    if (moved === undefined) return;
    next.splice(index + by, 0, moved);
    save(next, { row: index + by, act: by < 0 ? 'up' : 'down' });
  }

  function remove(index: number) {
    const gone = items[index];
    if (gone === undefined) return;
    save(
      items.filter((_, at) => at !== index),
      { row: Math.min(index, items.length - 2), act: 'edit' },
      (answered) => {
        toast({
          message: `${gone.name} deleted`,
          action: {
            label: 'Undo',
            onAction: () => {
              void undo(gone, index, answered);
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
        <ul ref={list} className="record-list" aria-label={`Templates of ${project.key}`}>
          {items.map((template, index) => (
            <TemplateRow
              // the position holds across a rename, so the focus returns to the same button
              key={index}
              template={template}
              index={index}
              first={index === 0}
              last={index === items.length - 1}
              busy={put.isPending}
              onEdit={() => {
                setEditing({ template, base: query.data });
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
      {isVersionConflict(put.error) ? (
        <Conflict
          busy={query.isFetching}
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
          base={editing.base}
          original={editing.template}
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

// The button of a new template; it stays reachable at the limit to show why it does nothing.
function NewTemplate({ project }: { project: Project }) {
  const templates = useQuery(ticketTemplatesQuery(project.id));
  const [creating, setCreating] = useState<TicketTemplates | null>(null);
  const full = (templates.data?.items.length ?? 0) >= TEMPLATES_MAX;
  const locked = templates.data === undefined || full;
  return (
    <>
      <IconButton
        icon="add"
        variant="primary"
        aria-haspopup="dialog"
        label={full ? `${TEMPLATE_NEW}. ${AT_MAX}` : TEMPLATE_NEW}
        aria-disabled={locked}
        data-new-template
        onClick={() => {
          if (!locked) setCreating(templates.data);
        }}
      />
      {creating !== null && (
        <TemplateDialog
          projectId={project.id}
          base={creating}
          original={null}
          onClose={() => {
            setCreating(null);
          }}
        />
      )}
    </>
  );
}

function Body({ projects }: { projects: Project[] }) {
  const [chosen, setChosen] = useState<string | null>(null);
  const ordered = [...projects].sort((a, b) => a.key.localeCompare(b.key));
  const project = ordered.find((each) => each.id === chosen) ?? ordered[0];
  if (project === undefined) return null;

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
        <NewTemplate key={project.id} project={project} />
      </div>
      <TemplateList key={project.id} project={project} />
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
