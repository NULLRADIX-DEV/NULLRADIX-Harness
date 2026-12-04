import { useId, useState, type SubmitEvent } from 'react';
import { CloseIcon } from '../../shared/ui/icons';
import { fieldErrors, hasUnplacedProblem } from '../../shared/api/fieldErrors';
import { FieldError, FormError } from '../../shared/ui/FormError';
import type { Board } from '../boards/queries';
import { PRIORITY_OPTIONS, isPriority, splitList } from '../tickets/labels';
import {
  useCreateTicket,
  type CreateTicketInput,
  type Priority,
  type Ticket,
  type TicketStatus,
} from '../tickets/queries';
import { DependencyPicker } from '../dependencies/DependencyPicker';
import '../dependencies/dependencies.css';
import { ACCEPTANCE_QUESTION, createProblem, duplicateOf } from './messages';
import { Dialog } from '../../shared/ui/Dialog';
import { Input } from '../../shared/ui/Input';
import { Button } from '../../shared/ui/Button';
import { DiscardPrompt } from '../../shared/ui/DiscardPrompt';
import { Combobox } from '../../shared/ui/Combobox';
import { Select } from '../../shared/ui/Select';
import { useTicketLabelChoices } from '../knownValues/queries';
import { canSwitchAuto, withAuto, type AutoLabels } from '../tickets/autoLabel';
import { AutoSwitch } from './AutoSwitch';
import { useAutoLabels } from './useAutoLabels';

const SHOWN_FIELDS = ['title', 'description', 'labels', 'acceptance'];

interface Draft {
  title: string;
  description: string;
  priority: Priority;
  labels: string;
  acceptance: string;
  dependsOn: readonly string[];
  needsPlanning: boolean;
  auto: boolean;
}

const EMPTY: Draft = {
  title: '',
  description: '',
  priority: 'normal',
  labels: '',
  acceptance: '',
  dependsOn: [],
  needsPlanning: true,
  auto: false,
};

export interface TicketPrefill {
  title: string;
  status: TicketStatus;
}

// The labels as typed, and the switch where the dispatcher's labels are known and can express it.
function labelsOf(draft: Draft, opt: AutoLabels | null): string[] {
  const typed = splitList(draft.labels);
  return opt !== null && canSwitchAuto(opt) ? withAuto(typed, draft.auto, opt) : typed;
}

function inputOf(
  draft: Draft,
  opt: AutoLabels | null,
  allowDuplicate: boolean,
  status: TicketStatus | undefined,
): CreateTicketInput {
  const description = draft.description.trim();
  const acceptance = draft.acceptance.trim();
  return {
    title: draft.title.trim(),
    priority: draft.priority,
    labels: labelsOf(draft, opt),
    dependsOn: [...draft.dependsOn],
    needsPlanning: draft.needsPlanning,
    ...(status === undefined ? {} : { status }),
    ...(description === '' ? {} : { description: draft.description }),
    ...(acceptance === '' ? {} : { acceptance }),
    ...(allowDuplicate ? { allowDuplicate } : {}),
  };
}

// New ticket on a board; with input, cancel and Escape ask before they discard it.
export function NewTicketDialog({
  board,
  prefill,
  onClose,
  onCreated,
}: {
  board: Board;
  prefill?: TicketPrefill | null;
  onClose: () => void;
  onCreated: (ticket: Ticket) => void;
}) {
  const [draft, setDraft] = useState<Draft>(() => ({ ...EMPTY, title: prefill?.title ?? '' }));
  const [asking, setAsking] = useState(false);
  const create = useCreateTicket();
  const titleId = useId();
  const labelsId = useId();
  const errorId = useId();
  const problems = fieldErrors(create.error);
  const aria = (field: string) =>
    problems[field]
      ? { 'aria-invalid': true as const, 'aria-describedby': `${errorId}-${field}` }
      : {};
  const labels = useTicketLabelChoices(board.projectId, board.id);
  const opt = useAutoLabels();
  const dirty =
    draft.dependsOn.length > 0 ||
    draft.priority !== EMPTY.priority ||
    draft.needsPlanning !== EMPTY.needsPlanning ||
    draft.auto !== EMPTY.auto ||
    [draft.title, draft.description, draft.labels, draft.acceptance]
      .map((text) => text.trim())
      .some((text) => text !== '');
  const duplicate = duplicateOf(create.error);

  function edit(change: Partial<Draft>) {
    setDraft((previous) => ({ ...previous, ...change }));
  }

  function send(allowDuplicate: boolean) {
    create.mutate(
      {
        projectId: board.projectId,
        boardId: board.id,
        input: inputOf(draft, opt, allowDuplicate, prefill?.status),
      },
      { onSuccess: onCreated },
    );
  }

  function submit(event: SubmitEvent<HTMLFormElement>) {
    event.preventDefault();
    if (draft.title.trim() === '' || create.isPending) return;
    send(false);
  }

  function cancel() {
    if (create.isPending) return;
    if (dirty) setAsking(true);
    else onClose();
  }

  return (
    <Dialog
      labelledBy={titleId}
      onSubmit={submit}
      onBackdrop={cancel}
      onEscape={() => {
        if (asking) setAsking(false);
        else cancel();
      }}
    >
      <h2 id={titleId}>New ticket on {board.name}</h2>
      <label className="field">
        <span>Title</span>
        <input
          value={draft.title}
          autoComplete="off"
          {...aria('title')}
          onChange={(event) => {
            edit({ title: event.target.value });
          }}
        />
      </label>
      <FieldError id={`${errorId}-title`} message={problems['title']} />
      <label className="field">
        <span>Description</span>
        <Input
          multiline
          rows={6}
          {...aria('description')}
          value={draft.description}
          onChange={(text) => {
            edit({ description: text });
          }}
        />
      </label>
      <FieldError id={`${errorId}-description`} message={problems['description']} />
      <div className="db-fields">
        <label className="field">
          <span>Priority</span>
          <Select
            value={draft.priority}
            options={PRIORITY_OPTIONS}
            onChange={(priority) => {
              if (isPriority(priority)) edit({ priority });
            }}
          />
        </label>
        <div>
          <label className="field">
            <span id={labelsId}>Labels</span>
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
          <FieldError id={`${errorId}-labels`} message={problems['labels']} />
        </div>
        <div className="field" role="group" aria-label="Depends on">
          <span>Depends on</span>
          {draft.dependsOn.length > 0 && (
            <div className="dep-row">
              {draft.dependsOn.map((key) => (
                <span key={key} className="dep-item">
                  <span className="dep">{key}</span>
                  <button
                    type="button"
                    className="dep-remove"
                    aria-label={`Remove ${key}`}
                    title={`Remove ${key}`}
                    onClick={() => {
                      edit({ dependsOn: draft.dependsOn.filter((each) => each !== key) });
                    }}
                  >
                    <CloseIcon />
                  </button>
                </span>
              ))}
            </div>
          )}
          <DependencyPicker
            target={{
              projectId: board.projectId,
              boardId: board.id,
              key: null,
              dependsOn: draft.dependsOn,
            }}
            busy={create.isPending}
            onAdd={(key) => {
              edit({ dependsOn: [...draft.dependsOn, key] });
              return Promise.resolve(true);
            }}
          />
        </div>
        <AutoSwitch
          on={draft.auto}
          opt={opt}
          onChange={(auto) => {
            edit({ auto });
          }}
        />
        <label className="option-row db-field-check wide">
          <input
            type="checkbox"
            checked={draft.needsPlanning}
            onChange={(event) => {
              edit({ needsPlanning: event.target.checked });
            }}
          />
          <span>Needs planning</span>
        </label>
      </div>
      <label className="field">
        <span>Acceptance</span>
        <Input
          multiline
          rows={3}
          {...aria('acceptance')}
          placeholder={ACCEPTANCE_QUESTION}
          value={draft.acceptance}
          onChange={(text) => {
            edit({ acceptance: text });
          }}
        />
      </label>
      <FieldError id={`${errorId}-acceptance`} message={problems['acceptance']} />
      <FormError
        message={
          hasUnplacedProblem(create.error, SHOWN_FIELDS) ? createProblem(create.error) : null
        }
      />
      {asking ? (
        <DiscardPrompt
          onDiscard={onClose}
          onKeep={() => {
            setAsking(false);
          }}
        />
      ) : (
        <div className="actions">
          <Button
            type="submit"
            variant="primary"
            disabled={create.isPending || draft.title.trim() === ''}
          >
            Create
          </Button>
          {duplicate !== null && (
            <Button
              type="button"
              disabled={create.isPending}
              onClick={() => {
                send(true);
              }}
            >
              Create anyway
            </Button>
          )}
          <Button type="button" disabled={create.isPending} onClick={cancel}>
            Cancel
          </Button>
        </div>
      )}
    </Dialog>
  );
}
