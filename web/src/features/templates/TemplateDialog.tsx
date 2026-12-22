import { useQuery } from '@tanstack/react-query';
import { useId, useState } from 'react';
import { isVersionConflict } from '../../shared/api/errors';
import { fieldErrors, hasUnplacedProblem } from '../../shared/api/fieldErrors';
import { problemMessage } from '../../shared/api/problemMessage';
import { Combobox } from '../../shared/ui/Combobox';
import { ConflictChoice } from '../../shared/ui/ConflictChoice';
import { FieldError, FormError } from '../../shared/ui/FormError';
import { Select } from '../../shared/ui/Select';
import { FormDialog } from '../settings/FormDialog';
import { useOpenedItem } from '../settings/openedItem';
import { useProjectLabelChoices } from '../knownValues/queries';
import { PRIORITY_OPTIONS, isPriority, splitList } from '../tickets/labels';
import type { Priority } from '../tickets/queries';
import {
  ACCEPTANCE_MAX,
  DESCRIPTION_MAX,
  CONFLICT_MESSAGE,
  LABELS_MAX,
  NAME_MAX,
  TEMPLATE_FIELD,
  TEMPLATE_NEW,
} from './labels';
import {
  ticketTemplatesQuery,
  usePutTicketTemplates,
  type TicketTemplate,
  type TicketTemplates,
} from './queries';

const NO_PRIORITY = 'none';
const PRIORITIES = [{ value: NO_PRIORITY, label: 'None' }, ...PRIORITY_OPTIONS];
const TOO_MANY_LABELS = `Use at most ${String(LABELS_MAX)} labels.`;
const NAME_TOO_LONG = `Use at most ${String(NAME_MAX)} characters.`;
const GONE = 'This template no longer exists.';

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

// The server dedupes labels ignoring case, so the cap counts them that way.
function distinctLabels(text: string): number {
  return new Set(splitList(text).map((label) => label.toLowerCase())).size;
}

// The form of one template; `original` is null for a new one, `base` the list it opened on.
export function TemplateDialog({
  projectId,
  base,
  original,
  onClose,
}: {
  projectId: string;
  base: TicketTemplates;
  original: TicketTemplate | null;
  onClose: () => void;
}) {
  const start = draftOf(original);
  const [draft, setDraft] = useState(start);
  // the index of the last save sent, which the field problems of the answer refer to
  const [sent, setSent] = useState<number | null>(null);
  const put = usePutTicketTemplates();
  const templates = useQuery(ticketTemplatesQuery(projectId));
  const latest = templates.data ?? base;
  const [opened, rebase] = useOpenedItem(latest);
  const labels = useProjectLabelChoices(projectId);
  const nameId = useId();
  const priorityId = useId();
  const labelsId = useId();
  const descriptionId = useId();
  const acceptanceId = useId();
  const errorId = useId();

  const positionIn = (list: TicketTemplates) =>
    original === null
      ? list.items.length
      : list.items.findIndex((item) => item.name === original.name);
  const index = positionIn(opened);
  const gone = index < 0;
  const labelCount = distinctLabels(draft.labels);
  const nameLength = Array.from(draft.name.trim()).length;
  const changed = JSON.stringify(draft) !== JSON.stringify(start);
  const problems = fieldErrors(put.error);
  const at = sent ?? index;
  const own = (field: string) => problems[`items[${String(at)}].${field}`];
  const nameProblem = nameLength > NAME_MAX ? NAME_TOO_LONG : own('name');
  const labelsProblem = labelCount > LABELS_MAX ? TOO_MANY_LABELS : own('labels');
  const aria = (field: string, problem: string | undefined) =>
    problem === undefined
      ? {}
      : { 'aria-invalid': true as const, 'aria-describedby': `${errorId}-${field}` };
  const placed = SHOWN.map((field) => `items[${String(at)}].${field}`);

  function edit(change: Partial<Draft>) {
    setDraft((previous) => ({ ...previous, ...change }));
  }

  // The list is the one the form opened on, until the person loads a newer one.
  function submit(from: TicketTemplates) {
    const target = positionIn(from);
    if (target < 0) return;
    const next = [...from.items];
    next[target] = templateOf(draft);
    setSent(target);
    put.mutate({ projectId, version: from.version, items: next }, { onSuccess: onClose });
  }

  return (
    <FormDialog
      title={original === null ? TEMPLATE_NEW : `Edit ${original.name}`}
      submitLabel={original === null ? 'Add template' : 'Save'}
      wide
      ready={
        draft.name.trim() !== '' &&
        nameLength <= NAME_MAX &&
        labelCount <= LABELS_MAX &&
        changed &&
        !gone
      }
      pending={put.isPending}
      dirty={changed}
      onSubmit={() => {
        submit(opened);
      }}
      onClose={onClose}
    >
      <label className="field">
        <span id={nameId}>{TEMPLATE_FIELD.name}</span>
        <input
          aria-labelledby={nameId}
          value={draft.name}
          autoComplete="off"
          autoFocus
          {...aria('name', nameProblem)}
          onChange={(event) => {
            edit({ name: event.target.value });
          }}
        />
      </label>
      <FieldError id={`${errorId}-name`} message={nameProblem} />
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
              {...aria('labels', labelsProblem)}
              value={draft.labels}
              options={labels.options}
              groups={labels.groups}
              problem={labels.problem}
              separator=","
              placeholder="comma separated"
              onChange={(text) => {
                edit({ labels: text });
              }}
            />
          </label>
          <FieldError id={`${errorId}-labels`} message={labelsProblem} />
        </div>
      </div>
      <label className="field">
        <span id={descriptionId}>{TEMPLATE_FIELD.description}</span>
        <textarea
          aria-labelledby={descriptionId}
          rows={6}
          value={draft.description}
          maxLength={DESCRIPTION_MAX}
          {...aria('description', own('description'))}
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
          {...aria('acceptance', own('acceptance'))}
          onChange={(event) => {
            edit({ acceptance: event.target.value });
          }}
        />
      </label>
      <FieldError id={`${errorId}-acceptance`} message={own('acceptance')} />
      {gone && <FormError message={GONE} />}
      {isVersionConflict(put.error) ? (
        <ConflictChoice
          label="Save conflict"
          message={CONFLICT_MESSAGE}
          reloadLabel="Load current"
          busy={put.isPending}
          loaded={latest.version !== opened.version}
          autoFocus
          onReload={() => {
            put.reset();
            rebase();
          }}
          onKeep={() => {
            rebase();
            submit(latest);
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
