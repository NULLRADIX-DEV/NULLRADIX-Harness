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
import { autoAfterTyping, withAuto, type AutoLabels } from '../tickets/autoLabel';
import { AutoSwitch } from './AutoSwitch';
import { startsRun } from '../tickets/runColumns';
import { LABELS_UNREADABLE, useAutoLabelsState, useReadAutoLabels } from './useAutoLabels';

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

function inputOf(
  draft: Draft,
  opt: AutoLabels,
  allowDuplicate: boolean,
  status: TicketStatus | undefined,
): CreateTicketInput {
  const description = draft.description.trim();
  const acceptance = draft.acceptance.trim();
  return {
    title: draft.title.trim(),
    priority: draft.priority,
    labels: withAuto(splitList(draft.labels), draft.auto, opt),
    dependsOn: [...draft.dependsOn],
    needsPlanning: draft.needsPlanning,
    ...(status === undefined || startsRun(status) ? {} : { status }),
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
  const { opt, failed } = useAutoLabelsState();
  const readLabels = useReadAutoLabels();
  const [settledFor, setSettledFor] = useState<AutoLabels | null>(null);
  const [reading, setReading] = useState(false);
  const [unreadable, setUnreadable] = useState(false);
  const pending = create.isPending || reading;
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

  // Labels typed before the dispatcher labels were known: they decide the switch once known.
  if (opt !== null && opt !== settledFor) {
    setSettledFor(opt);
    setDraft((previous) => ({
      ...previous,
      auto: autoAfterTyping(previous.auto, [], splitList(previous.labels), opt),
    }));
  }

  function editLabels(text: string) {
    setDraft((previous) => ({
      ...previous,
      labels: text,
      auto:
        opt === null
          ? previous.auto
          : autoAfterTyping(previous.auto, splitList(previous.labels), splitList(text), opt),
    }));
  }

  // The switch decides what the typed labels say about it.
  function editAuto(auto: boolean) {
    if (opt === null) return;
    const contradicting = auto ? opt.optOutLabel : opt.optInLabel;
    setDraft((previous) => ({
      ...previous,
      auto,
      labels: splitList(previous.labels)
        .filter((label) => label !== contradicting)
        .join(', '),
    }));
  }

  // The labels of the dispatcher are read first: Manual is a label under some configurations.
  async function send(allowDuplicate: boolean) {
    setUnreadable(false);
    setReading(true);
    let known: AutoLabels;
    try {
      known = await readLabels();
    } catch {
      setUnreadable(true);
      return;
    } finally {
      setReading(false);
    }
    // typed before the labels were known: the typed labels of the switch decide it
    const auto =
      opt === null ? autoAfterTyping(draft.auto, [], splitList(draft.labels), known) : draft.auto;
    create.mutate(
      {
        projectId: board.projectId,
        boardId: board.id,
        input: inputOf({ ...draft, auto }, known, allowDuplicate, prefill?.status),
      },
      { onSuccess: onCreated },
    );
  }

  function submit(event: SubmitEvent<HTMLFormElement>) {
    event.preventDefault();
    if (draft.title.trim() === '' || pending) return;
    void send(false);
  }

  function cancel() {
    if (pending) return;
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
              onChange={editLabels}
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
        <AutoSwitch on={draft.auto} opt={opt} failed={failed} onChange={editAuto} />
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
          unreadable
            ? LABELS_UNREADABLE
            : hasUnplacedProblem(create.error, SHOWN_FIELDS)
              ? createProblem(create.error)
              : null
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
          <Button type="submit" variant="primary" disabled={pending || draft.title.trim() === ''}>
            Create
          </Button>
          {duplicate !== null && (
            <Button
              type="button"
              disabled={pending}
              onClick={() => {
                void send(true);
              }}
            >
              Create anyway
            </Button>
          )}
          <Button type="button" disabled={pending} onClick={cancel}>
            Cancel
          </Button>
        </div>
      )}
    </Dialog>
  );
}
