import { useId, useState } from 'react';
import { ApiProblemError } from '../../shared/api/errors';
import { DiscardPrompt } from '../../shared/ui/DiscardPrompt';
import { FieldError, FormError } from '../../shared/ui/FormError';
import { Select } from '../../shared/ui/Select';
import { FormDialog } from '../settings/FormDialog';
import { EstimateFacts } from './EstimateFacts';
import { LEVELS, LEVEL_LABELS, MODES, MODE_LABELS, minutesProblem } from './format';
import { confirmFields, confirmProblem } from './messages';
import {
  useConfirmEstimate,
  useEstimate,
  type ConfirmInput,
  type Estimate,
  type EstimateLevel,
  type EstimateMode,
} from './queries';
import './estimates.css';

interface Form {
  minutes: string;
  level: EstimateLevel;
  mode: EstimateMode;
}

const EMPTY: Form = { minutes: '', level: 'medium', mode: 'single' };

// The states the daemon confirms and splits; a running or outdated estimate waits.
export function takesChange(estimate: Estimate): boolean {
  return (
    estimate.state === 'proposed' || estimate.state === 'confirmed' || estimate.state === 'failed'
  );
}

// What the estimate says now: the confirmed values, else the proposal of the model.
function formOf(estimate: Estimate): Form {
  return {
    minutes: estimate.minutes == null ? '' : String(estimate.minutes),
    level: estimate.level ?? estimate.proposedLevel ?? 'medium',
    mode: estimate.mode ?? estimate.proposedMode ?? 'single',
  };
}

function sameForm(a: Form, b: Form): boolean {
  return a.minutes === b.minutes && a.level === b.level && a.mode === b.mode;
}

// Only what the person changed is sent; the rest of the proposal stands.
function changeOf(estimate: Estimate, form: Form): ConfirmInput {
  const kept = {
    minutes: estimate.minutes == null ? null : String(estimate.minutes),
    level: estimate.level ?? estimate.proposedLevel ?? null,
    mode: estimate.mode ?? estimate.proposedMode ?? null,
  };
  return {
    ...(form.minutes.trim() === kept.minutes ? {} : { minutes: Number(form.minutes.trim()) }),
    ...(form.level === kept.level ? {} : { level: form.level }),
    ...(form.mode === kept.mode ? {} : { mode: form.mode }),
  };
}

function hintOf(estimate: Estimate | null, status: string): string | undefined {
  if (estimate === null) return undefined;
  if (status !== 'planned') {
    return 'This ticket is not planned, so the estimate only shows. Estimate again and Split are in the ticket panel.';
  }
  switch (estimate.state) {
    case 'proposed':
      return 'Confirm the estimate, or change it first.';
    case 'confirmed':
      return 'Change the confirmed estimate. A new level or time makes a new budget.';
    case 'failed':
      return 'The model made no estimate. Set it by hand.';
    case 'stale':
      return 'The plan changed after the estimate. Estimate again in the ticket panel.';
    case 'running':
      return 'The estimate is running.';
  }
}

// The estimate of a ticket to confirm or change; Split is offered when the caller can open it.
export function EstimateDialog({
  ticketKey,
  status,
  onSplit,
  onClose,
}: {
  ticketKey: string;
  // the status of the ticket: only a planned one takes a change
  status: string;
  onSplit?: (() => void) | undefined;
  onClose: () => void;
}) {
  const query = useEstimate(ticketKey);
  const confirm = useConfirmEstimate();
  const errorIds = { minutes: useId(), level: useId(), mode: useId() };
  // the version the person reads; the form follows it while nothing is typed
  const [seen, setSeen] = useState<Estimate | null>(null);
  const [form, setForm] = useState<Form>(EMPTY);
  const [local, setLocal] = useState<string | null>(null);
  const [splitting, setSplitting] = useState(false);
  const fresh = query.data ?? null;
  const dirty = seen !== null && !sameForm(form, formOf(seen));
  const conflict =
    confirm.error instanceof ApiProblemError && confirm.error.code === 'version-conflict';
  if (
    fresh !== null &&
    (seen === null || (fresh.version !== seen.version && (!dirty || conflict)))
  ) {
    setSeen(fresh);
    if (!dirty) setForm(formOf(fresh));
  }

  const fields = confirmFields(confirm.error);
  const minutesError = local ?? fields.minutes;
  const editable = seen !== null && status === 'planned' && takesChange(seen);
  const set = (patch: Partial<Form>) => {
    setForm((current) => ({ ...current, ...patch }));
    setLocal(null);
    if (confirm.isError) confirm.reset();
  };

  function submit() {
    if (seen === null) return;
    const problem = minutesProblem(form.minutes);
    if (problem !== null) {
      setLocal(problem);
      return;
    }
    confirm.mutate(
      { ticketKey, version: seen.version, change: changeOf(seen, form) },
      { onSuccess: onClose },
    );
  }

  let body;
  if (seen === null) {
    const message = query.isError
      ? 'Could not load the estimate.'
      : query.data === null
        ? 'This ticket has no estimate yet.'
        : 'Loading the estimate...';
    body = <p className="muted">{message}</p>;
  } else {
    body = (
      <>
        <EstimateFacts estimate={seen} />
        <div className="form-row">
          <div className="field-group">
            <label className="field">
              <span>Minutes</span>
              <input
                inputMode="numeric"
                autoComplete="off"
                value={form.minutes}
                disabled={!editable}
                aria-invalid={minutesError !== undefined}
                aria-describedby={minutesError === undefined ? undefined : errorIds.minutes}
                onChange={(event) => {
                  set({ minutes: event.target.value });
                }}
              />
            </label>
            <FieldError id={errorIds.minutes} message={minutesError} />
          </div>
          <div className="field-group">
            <label className="field">
              <span>Level</span>
              <Select
                disabled={!editable}
                aria-invalid={fields.level === undefined ? undefined : true}
                aria-describedby={fields.level === undefined ? undefined : errorIds.level}
                value={form.level}
                options={LEVELS.map((level) => ({ value: level, label: LEVEL_LABELS[level] }))}
                onChange={(level) => {
                  set({ level: LEVELS.find((each) => each === level) ?? form.level });
                }}
              />
            </label>
            <FieldError id={errorIds.level} message={fields.level} />
          </div>
          <div className="field-group">
            <label className="field">
              <span>Mode</span>
              <Select
                disabled={!editable}
                aria-invalid={fields.mode === undefined ? undefined : true}
                aria-describedby={fields.mode === undefined ? undefined : errorIds.mode}
                value={form.mode}
                options={MODES.map((mode) => ({ value: mode, label: MODE_LABELS[mode] }))}
                onChange={(mode) => {
                  set({ mode: MODES.find((each) => each === mode) ?? form.mode });
                }}
              />
            </label>
            <FieldError id={errorIds.mode} message={fields.mode} />
          </div>
        </div>
        <FormError message={confirmProblem(confirm.error, fields)} />
        {splitting && onSplit !== undefined && (
          <DiscardPrompt
            label="Discard changes"
            message="Split drops your changes. Go on?"
            onDiscard={onSplit}
            onKeep={() => {
              setSplitting(false);
            }}
          />
        )}
      </>
    );
  }

  const split = seen !== null && editable && seen.split.length >= 2 ? onSplit : undefined;
  return (
    <FormDialog
      title={`Estimate of ${ticketKey}`}
      hint={hintOf(seen, status)}
      submitLabel="Confirm"
      ready={editable}
      pending={confirm.isPending}
      dirty={dirty}
      wide
      onSubmit={submit}
      onClose={onClose}
      {...(split !== undefined
        ? {
            secondary: {
              label: 'Split',
              ready: !confirm.isPending,
              onClick: () => {
                if (dirty) setSplitting(true);
                else split();
              },
            },
          }
        : {})}
    >
      {body}
    </FormDialog>
  );
}
