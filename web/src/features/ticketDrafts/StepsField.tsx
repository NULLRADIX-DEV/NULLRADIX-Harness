import { useEffect, useId, useRef, type KeyboardEvent } from 'react';
import { Button } from '../../shared/ui/Button';
import { FieldError } from '../../shared/ui/FormError';
import { IconButton } from '../../shared/ui/IconButton';
import { editStep, insertStep, moveStep, removeStep } from './draftEdit';
import { DRAFT_STEPS_MAX, STEP_MAX, trimText, type DraftStep } from './draftModel';

// Where the focus goes once the list has changed: a step's text, or one of its buttons.
type Target = { id: number; part: 'text' | 'up' | 'down' } | 'add';

// The work steps of a draft: add, edit, remove and reorder, at most 30.
export function StepsField({
  steps,
  problem,
  onSteps,
}: {
  steps: readonly DraftStep[];
  problem: string | undefined;
  onSteps: (steps: DraftStep[]) => void;
}) {
  const labelId = useId();
  const errorId = useId();
  const list = useRef<HTMLOListElement>(null);
  const adder = useRef<HTMLDivElement>(null);
  const focusAfter = useRef<Target | null>(null);
  const full = steps.length >= DRAFT_STEPS_MAX;

  useEffect(() => {
    const target = focusAfter.current;
    if (target === null) return;
    focusAfter.current = null;
    if (target === 'add') {
      adder.current?.querySelector('button')?.focus();
      return;
    }
    const row = list.current?.querySelector<HTMLElement>(`[data-step="${String(target.id)}"]`);
    const [up, down] = Array.from(row?.querySelectorAll<HTMLElement>('button') ?? []);
    const wanted = { text: row?.querySelector<HTMLElement>('input'), up, down }[target.part];
    // a button at the end of the list is off: the other one takes the focus
    const other = target.part === 'up' ? down : up;
    const takes = (node: HTMLElement | null | undefined) =>
      node !== null && node !== undefined && !node.matches(':disabled');
    (takes(wanted) ? wanted : other)?.focus();
  }, [steps]);

  function insert(at: number) {
    const next = insertStep(steps, at);
    const added = next[at];
    if (next.length === steps.length || added === undefined) return;
    focusAfter.current = { id: added.id, part: 'text' };
    onSteps(next);
  }

  function remove(at: number) {
    const next = removeStep(steps, at);
    const near = next[Math.min(at, next.length - 1)];
    focusAfter.current = near === undefined ? 'add' : { id: near.id, part: 'text' };
    onSteps(next);
  }

  function move(step: DraftStep, at: number, by: -1 | 1) {
    focusAfter.current = { id: step.id, part: by === -1 ? 'up' : 'down' };
    onSteps(moveStep(steps, at, by));
  }

  // Enter belongs to the step, so it never creates the tickets
  function onEnter(event: KeyboardEvent<HTMLInputElement>, at: number) {
    if (event.key !== 'Enter') return;
    event.preventDefault();
    if (trimText(event.currentTarget.value) !== '') insert(at + 1);
  }

  return (
    <div
      className="draft-field"
      role="group"
      aria-labelledby={labelId}
      aria-describedby={problem === undefined ? undefined : errorId}
    >
      <div className="draft-field-head">
        <span id={labelId} className="draft-field-label">
          Steps
        </span>
        <span className="muted draft-count">
          {String(steps.length)} / {String(DRAFT_STEPS_MAX)}
        </span>
      </div>
      {steps.length > 0 && (
        <ol ref={list} className="draft-steps">
          {steps.map((step, at) => (
            <li key={step.id} className="draft-step-row" data-step={step.id}>
              <span className="draft-step-number">{at + 1}.</span>
              <input
                aria-label={`Step ${String(at + 1)}`}
                aria-invalid={problem !== undefined && at === 0 ? true : undefined}
                aria-describedby={problem !== undefined && at === 0 ? errorId : undefined}
                value={step.text}
                maxLength={STEP_MAX}
                autoComplete="off"
                onChange={(event) => {
                  onSteps(editStep(steps, at, event.target.value));
                }}
                onKeyDown={(event) => {
                  onEnter(event, at);
                }}
              />
              <IconButton
                icon="up"
                label={`Move step ${String(at + 1)} up`}
                disabled={at === 0}
                onClick={() => {
                  move(step, at, -1);
                }}
              />
              <IconButton
                icon="down"
                label={`Move step ${String(at + 1)} down`}
                disabled={at === steps.length - 1}
                onClick={() => {
                  move(step, at, 1);
                }}
              />
              <IconButton
                icon="remove"
                label={`Remove step ${String(at + 1)}`}
                onClick={() => {
                  remove(at);
                }}
              />
            </li>
          ))}
        </ol>
      )}
      <FieldError id={errorId} message={problem} />
      <div ref={adder} className="draft-field-add">
        <Button
          type="button"
          className="small"
          disabled={full}
          onClick={() => {
            insert(steps.length);
          }}
        >
          Add step
        </Button>
        {full && <span className="muted">At most {String(DRAFT_STEPS_MAX)} steps.</span>}
      </div>
    </div>
  );
}
