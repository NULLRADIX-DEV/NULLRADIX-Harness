import { useQuery } from '@tanstack/react-query';
import { useId, useState } from 'react';
import { fieldErrors, hasUnplacedProblem } from '../../shared/api/fieldErrors';
import { problemMessage } from '../../shared/api/problemMessage';
import { Combobox } from '../../shared/ui/Combobox';
import { FieldError, FormError } from '../../shared/ui/FormError';
import { Select } from '../../shared/ui/Select';
import { FormDialog } from '../settings/FormDialog';
import { useProjectLabelChoices } from '../knownValues/queries';
import { PRIORITY_OPTIONS, isPriority, splitList } from '../tickets/labels';
import type { Priority } from '../tickets/queries';
import { ConflictNotice, isConflict } from './ConflictNotice';
import {
  ACCEPTANCE_MAX,
  DESCRIPTION_MAX,
  LABELS_MAX,
  NAME_MAX,
  TEMPLATE_FIELD,
  TEMPLATE_NEW,
} from './labels';
import { ticketTemplatesQuery, usePutTicketTemplates, type TicketTemplate } from './queries';

const NO_PRIORITY = 'none';
const PRIORITIES = [{ value: NO_PRIORITY, label: 'None' }, ...PRIORITY_OPTIONS];
const TOO_MANY_LABELS = `Use at most ${String(LABELS_MAX)} labels.`;

interface Draft {
  name: string;
  priority: Priority | null;
  labels: string;
  description: string;
  acceptance: string;
}

function draftOf(template: TicketTemplate | null): Draft {
  return {
    name: template?.name ?? '',
    priority: template?.priority ?? null,
    labels: template?.labels.join(', ') ?? '',
    description: template?.description ?? '',
    acceptance: template?.acceptance ?? '',
  };
}

function templateOf(draft: Draft): TicketTemplate {
  return {
    name: draft.name.trim(),
    description: draft.description,
    acceptance: draft.acceptance,
    labels: splitList(draft.labels),
    priority: draft.priority,
  };
}

const SHOWN = ['name', 'description', 'acceptance', 'labels'];

// The form of one template; `original` is null for a new one.
export function TemplateDialog({
  projectId,
  original,
  onClose,
}: {
  projectId: string;
  original: TicketTemplate | null;
  onClose: () => void;
}) {
  const start = draftOf(original);
  const [draft, setDraft] = useState(start);
  const put = usePutTicketTemplates();
  const templates = useQuery(ticketTemplatesQuery(projectId));
  const labels = useProjectLabelChoices(projectId);
  const nameId = useId();
  const priorityId = useId();
  const labelsId = useId();
  const descriptionId = useId();
  const acceptanceId = useId();
  const errorId = useId();

  const items = templates.data?.items ?? [];
  // the template is found by its first name, so a list that moved meanwhile does not matter
  const found = original === null ? -1 : items.findIndex((item) => item.name === original.name);
  const index = found >= 0 ? found : items.length;
  const labelCount = splitList(draft.labels).length;
  const changed = JSON.stringify(draft) !== JSON.stringify(start);
  const problems = fieldErrors(put.error);
  const own = (field: string) => problems[`items[${String(index)}].${field}`];
  const aria = (field: string) =>
    own(field) === undefined
      ? {}
      : { 'aria-invalid': true as const, 'aria-describedby': `${errorId}-${field}` };
  const placed = SHOWN.map((field) => `items[${String(index)}].${field}`);

  function edit(change: Partial<Draft>) {
    setDraft((previous) => ({ ...previous, ...change }));
  }

  function submit() {
    if (templates.data === undefined) return;
    const next = [...items];
    next[index] = templateOf(draft);
    put.mutate({ projectId, version: templates.data.version, items: next }, { onSuccess: onClose });
  }

  return (
    <FormDialog
      title={original === null ? TEMPLATE_NEW : `Edit ${original.name}`}
      submitLabel={original === null ? 'Add template' : 'Save'}
      wide
      ready={
        draft.name.trim() !== '' &&
        labelCount <= LABELS_MAX &&
        changed &&
        templates.data !== undefined
      }
      pending={put.isPending}
      dirty={changed}
      onSubmit={submit}
      onClose={onClose}
    >
      <label className="field">
        <span id={nameId}>{TEMPLATE_FIELD.name}</span>
        <input
          aria-labelledby={nameId}
          value={draft.name}
          maxLength={NAME_MAX}
          autoComplete="off"
          autoFocus
          {...aria('name')}
          onChange={(event) => {
            edit({ name: event.target.value });
          }}
        />
      </label>
      <FieldError id={`${errorId}-name`} message={own('name')} />
      <div className="db-fields">
        <label className="field">
          <span id={priorityId}>{TEMPLATE_FIELD.priority}</span>
          <Select
            aria-labelledby={priorityId}
            value={draft.priority ?? NO_PRIORITY}
            options={PRIORITIES}
            onChange={(value) => {
              edit({ priority: isPriority(value) ? value : null });
            }}
          />
        </label>
        <div>
          <label className="field">
            <span id={labelsId}>{TEMPLATE_FIELD.labels}</span>
            <Combobox
              aria-labelledby={labelsId}
              {...aria('labels')}
              value={draft.labels}
              options={labels.options}
              problem={labels.problem}
              separator=","
              placeholder="comma separated"
              onChange={(text) => {
                edit({ labels: text });
              }}
            />
          </label>
          <FieldError
            id={`${errorId}-labels`}
            message={labelCount > LABELS_MAX ? TOO_MANY_LABELS : own('labels')}
          />
        </div>
      </div>
      <label className="field">
        <span id={descriptionId}>{TEMPLATE_FIELD.description}</span>
        <textarea
          aria-labelledby={descriptionId}
          rows={6}
          value={draft.description}
          maxLength={DESCRIPTION_MAX}
          {...aria('description')}
          onChange={(event) => {
            edit({ description: event.target.value });
          }}
        />
      </label>
      <FieldError id={`${errorId}-description`} message={own('description')} />
      <label className="field">
        <span id={acceptanceId}>{TEMPLATE_FIELD.acceptance}</span>
        <textarea
          aria-labelledby={acceptanceId}
          rows={3}
          value={draft.acceptance}
          maxLength={ACCEPTANCE_MAX}
          {...aria('acceptance')}
          onChange={(event) => {
            edit({ acceptance: event.target.value });
          }}
        />
      </label>
      <FieldError id={`${errorId}-acceptance`} message={own('acceptance')} />
      {isConflict(put.error) ? (
        <ConflictNotice
          onLoad={() => {
            put.reset();
            void templates.refetch();
          }}
        />
      ) : (
        <FormError
          message={
            hasUnplacedProblem(put.error, placed)
              ? problemMessage(put.error, {}, 'Could not save the template.')
              : null
          }
        />
      )}
    </FormDialog>
  );
}
