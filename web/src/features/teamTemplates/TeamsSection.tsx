import { useQuery } from '@tanstack/react-query';
import { useState } from 'react';
import { problemMessage } from '../../shared/api/problemMessage';
import { Alert } from '../../shared/ui/Alert';
import { Badge } from '../../shared/ui/Badge';
import { EmptyState } from '../../shared/ui/EmptyState';
import { FormError } from '../../shared/ui/FormError';
import { IconButton } from '../../shared/ui/IconButton';
import { Panel } from '../../shared/ui/Panel';
import { Segmented } from '../../shared/ui/Segmented';
import { Select } from '../../shared/ui/Select';
import { Skeleton, SkeletonGroup } from '../../shared/ui/Skeleton';
import { Switch } from '../../shared/ui/Switch';
import { projectsQuery, type Project } from '../projects/queries';
import { SettingRow, labelIdOf } from '../settings/SettingRow';
import '../settings/listRows.css';
import { useSectionLabel } from '../settings/sectionContext';
import { budgetText, membersText, roundsText } from './draft';
import { DeleteTeamTemplateDialog } from './DeleteTeamTemplateDialog';
import {
  CONFLICT_MESSAGE,
  GLOBAL_SCOPE,
  GLOBAL_SCOPE_LABEL,
  PROBLEM_TEXT,
  TEAM_LABEL,
  TEAM_TEXT,
  TEMPLATES_MAX,
} from './labels';
import {
  teamSettingsQuery,
  teamTemplatesQuery,
  usePutTeamSettings,
  type Scope,
  type TeamTemplate,
} from './queries';
import { TeamTemplateDialog } from './TeamTemplateDialog';
import './teamTemplates.css';

const FIXED_DEFAULT = 'The global default stays; make another template the default first.';
const AT_MAX = `At most ${String(TEMPLATES_MAX)} templates per scope.`;

type Choice = 'inherit' | 'on' | 'off';

const CHOICES: readonly { value: Choice; label: string }[] = [
  { value: 'inherit', label: 'Inherit' },
  { value: 'on', label: 'On' },
  { value: 'off', label: 'Off' },
];

const SWITCH_ERRORS = {
  ...PROBLEM_TEXT,
  'version-conflict': `${CONFLICT_MESSAGE} The current value is shown.`,
};

// The template tickets get without a `team:` label: the project's default, else the global one.
function defaultOf(items: readonly TeamTemplate[] | undefined): TeamTemplate | null {
  const own = items?.find((each) => each.isDefault && each.projectId !== null);
  return own ?? items?.find((each) => each.isDefault) ?? null;
}

const FALLBACK = 'Tickets run with one agent when the default template cannot be used.';

function ByDefault({
  scope,
  project,
  templates,
}: {
  scope: Scope;
  project: Project | undefined;
  templates: readonly TeamTemplate[] | undefined;
}) {
  const settings = useQuery(teamSettingsQuery(scope));
  const global = useQuery(teamSettingsQuery(null));
  const put = usePutTeamSettings();
  const current = settings.data;
  const template = defaultOf(templates);
  const withTemplate = template === null ? '' : ` with the template ${template.name}`;
  const broken = template?.problem != null;
  const error = problemMessage(put.error, SWITCH_ERRORS, 'Could not save the setting.');
  const busy = current === undefined || put.isPending;

  function save(byDefault: boolean | null) {
    if (current === undefined) return;
    put.mutate({ scope, byDefault, version: current.version });
  }

  if (settings.isError) {
    return (
      <Alert
        tone="danger"
        title="Could not load the team setting."
        onRetry={() => {
          void settings.refetch();
        }}
      />
    );
  }

  const warning = broken && (
    <p className="team-problem">
      The default template {template.name} cannot be used: {template.problem}. {FALLBACK}
    </p>
  );

  if (project === undefined) {
    return (
      <>
        <SettingRow
          label={TEAM_TEXT.byDefault}
          hint={`Every ticket without the label team:single gets a team${withTemplate}. ${FALLBACK}`}
          error={error}
        >
          {(control) => (
            <Switch
              {...control}
              checked={current?.byDefault === true}
              disabled={busy}
              onChange={(checked) => {
                save(checked);
              }}
            />
          )}
        </SettingRow>
        {warning}
      </>
    );
  }

  const choice: Choice = current?.byDefault == null ? 'inherit' : current.byDefault ? 'on' : 'off';
  const effective = current?.effective === true;
  const follows =
    global.data === undefined
      ? ''
      : ` Inherit follows the global switch, which is ${global.data.effective ? 'on' : 'off'}.`;
  return (
    <>
      <SettingRow
        label={TEAM_TEXT.byDefault}
        hint={
          effective
            ? `Tickets of ${project.key} get a team${withTemplate} unless they carry team:single. ${FALLBACK}${follows}`
            : `Tickets of ${project.key} get one agent unless a label asks for a team.${follows}`
        }
        error={error}
      >
        {(control) => (
          <Segmented
            {...control}
            aria-labelledby={labelIdOf(control.id)}
            label={TEAM_TEXT.byDefault}
            disabled={busy}
            value={choice}
            options={CHOICES}
            onChange={(next) => {
              save(next === 'inherit' ? null : next === 'on');
            }}
          />
        )}
      </SettingRow>
      {warning}
    </>
  );
}

function TemplateRow({
  template,
  scope,
  shadowed,
  shadows,
  onEdit,
  onDelete,
}: {
  template: TeamTemplate;
  scope: Scope;
  shadowed: boolean;
  shadows: boolean;
  onEdit: () => void;
  onDelete: () => void;
}) {
  const { name } = template;
  // a global template shown under a project is changed in the global scope
  const inherited = scope !== null && template.projectId === null;
  const fixed = template.isDefault && template.projectId === null;
  return (
    <li className="record-row">
      <div className="record-line">
        <strong className="record-title">{name}</strong>
        <span className="record-meta">
          {template.isDefault && !inherited && (
            <Badge size="sm" tone="accent">
              Default
            </Badge>
          )}
          {inherited && (
            <Badge size="sm" {...(template.isDefault ? { tone: 'accent' as const } : {})}>
              {template.isDefault ? 'Global default' : 'Global'}
            </Badge>
          )}
          {shadows && (
            <Badge size="sm" tone="waiting">
              Shadows the global template
            </Badge>
          )}
          {shadowed && (
            <Badge size="sm" tone="waiting">
              Shadowed by a project template
            </Badge>
          )}
          {template.problem != null && (
            <Badge size="sm" tone="danger">
              Cannot be used
            </Badge>
          )}
          <span>{roundsText(template)}</span>
          <span>{budgetText(template)}</span>
          <span>{membersText(template)}</span>
        </span>
        {template.problem != null && <p className="team-problem">{template.problem}</p>}
        {!inherited && (
          <span className="record-actions">
            <IconButton
              icon="edit"
              variant="ghost"
              aria-haspopup="dialog"
              label={`Edit ${name}`}
              onClick={onEdit}
            />
            <IconButton
              icon="remove"
              variant="ghost"
              aria-haspopup="dialog"
              label={fixed ? `Delete ${name}. ${FIXED_DEFAULT}` : `Delete ${name}`}
              aria-disabled={fixed}
              onClick={() => {
                if (!fixed) onDelete();
              }}
            />
          </span>
        )}
      </div>
    </li>
  );
}

function Templates({ scope, project }: { scope: Scope; project: Project | undefined }) {
  const query = useQuery(teamTemplatesQuery(scope));
  const [editing, setEditing] = useState<TeamTemplate | null>(null);
  const [creating, setCreating] = useState(false);
  const [deleting, setDeleting] = useState<TeamTemplate | null>(null);
  const items = query.data;
  const own = items?.filter((each) => each.projectId === scope) ?? [];
  const globals = scope === null ? [] : (items?.filter((each) => each.projectId === null) ?? []);
  const ownNames = new Set(own.map((each) => each.name));
  const globalNames = new Set(globals.map((each) => each.name));
  const full = own.length >= TEMPLATES_MAX;
  const locked = items === undefined || full;
  const taken = (except: TeamTemplate | null) =>
    own.filter((each) => each.id !== except?.id).map((each) => each.name);

  return (
    <>
      <ByDefault scope={scope} project={project} templates={items} />
      <div className="settings-card-head">
        <h3>{TEAM_TEXT.templates}</h3>
        <IconButton
          icon="add"
          variant="primary"
          aria-haspopup="dialog"
          label={full ? `${TEAM_TEXT.newTemplate}. ${AT_MAX}` : TEAM_TEXT.newTemplate}
          aria-disabled={locked}
          onClick={() => {
            if (!locked) setCreating(true);
          }}
        />
      </div>
      {query.isPending && (
        <SkeletonGroup label="team templates" className="skeleton-stack">
          <Skeleton variant="block" height="56px" />
          <Skeleton variant="block" height="56px" />
        </SkeletonGroup>
      )}
      {query.isError && (
        <Alert
          tone="danger"
          title="Could not load the team templates."
          onRetry={() => {
            void query.refetch();
          }}
        />
      )}
      {items?.length === 0 && (
        <EmptyState title="No team templates." hint="Add one to let tickets get a team." />
      )}
      {items !== undefined && items.length > 0 && (
        <ul
          className="record-list"
          aria-label={scope === null ? 'Team templates' : `Team templates of ${project?.key ?? ''}`}
        >
          {[...own, ...globals].map((template) => (
            <TemplateRow
              key={template.id}
              template={template}
              scope={scope}
              shadows={template.projectId !== null && globalNames.has(template.name)}
              shadowed={
                scope !== null && template.projectId === null && ownNames.has(template.name)
              }
              onEdit={() => {
                setEditing(template);
              }}
              onDelete={() => {
                setDeleting(template);
              }}
            />
          ))}
        </ul>
      )}
      {full && <FormError message={AT_MAX} />}
      {creating && (
        <TeamTemplateDialog
          scope={scope}
          original={null}
          taken={taken(null)}
          onClose={() => {
            setCreating(false);
          }}
        />
      )}
      {editing !== null && (
        <TeamTemplateDialog
          scope={scope}
          original={editing}
          taken={taken(editing)}
          onClose={() => {
            setEditing(null);
          }}
        />
      )}
      {deleting !== null && (
        <DeleteTeamTemplateDialog
          scope={scope}
          template={deleting}
          onClose={() => {
            setDeleting(null);
          }}
        />
      )}
    </>
  );
}

function Body({ projects }: { projects: readonly Project[] }) {
  const [chosen, setChosen] = useState(GLOBAL_SCOPE);
  const ordered = [...projects].sort((a, b) => a.key.localeCompare(b.key));
  const project = ordered.find((each) => each.id === chosen);
  const scope: Scope = project?.id ?? null;
  return (
    <>
      <label className="field">
        <span id="team-scope">{TEAM_TEXT.scope}</span>
        <Select
          aria-labelledby="team-scope"
          value={project?.id ?? GLOBAL_SCOPE}
          options={[
            { value: GLOBAL_SCOPE, label: GLOBAL_SCOPE_LABEL },
            ...ordered.map((each) => ({ value: each.id, label: `${each.key} - ${each.name}` })),
          ]}
          onChange={setChosen}
        />
      </label>
      <Templates key={scope ?? GLOBAL_SCOPE} scope={scope} project={project} />
    </>
  );
}

export function TeamsSection() {
  const projects = useQuery(projectsQuery());
  const label = useSectionLabel(TEAM_LABEL);
  return (
    <Panel as="section" className="panel page-section settings-card" {...label}>
      <p className="muted">
        A team builds one ticket with an orchestrator, builders and reviewers. Templates say who is
        on it; a project can use its own.
      </p>
      {projects.isError && (
        <Alert
          tone="danger"
          title="Could not load the projects."
          onRetry={() => {
            void projects.refetch();
          }}
        />
      )}
      {!projects.isPending && <Body projects={projects.data ?? []} />}
      {projects.isPending && (
        <SkeletonGroup label="projects" className="skeleton-stack">
          <Skeleton variant="block" height="56px" />
        </SkeletonGroup>
      )}
    </Panel>
  );
}
