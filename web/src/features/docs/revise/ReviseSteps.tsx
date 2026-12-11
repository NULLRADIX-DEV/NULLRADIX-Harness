import { useEffect, useId, useRef, type ReactNode } from 'react';
import { Alert } from '../../../shared/ui/Alert';
import { Button } from '../../../shared/ui/Button';
import { FieldError, FormError } from '../../../shared/ui/FormError';
import { Input } from '../../../shared/ui/Input';
import { trimText } from '../../ticketDrafts/draftModel';
import { Elapsed } from '../../runs/RunningRow';
import { LineDiffView } from './LineDiffView';
import { INSTRUCTION_MAX } from './messages';

// The heading of a step takes the focus when the step shows, so the keyboard follows the dialog.
function StepHeading({ children }: { children: ReactNode }) {
  const heading = useRef<HTMLHeadingElement>(null);
  useEffect(() => {
    heading.current?.focus();
  }, []);
  return (
    <h3 ref={heading} tabIndex={-1} className="revise-step">
      {children}
    </h3>
  );
}

// UTF-16 units after trimming, as the daemon counts them.
export function instructionLength(text: string): number {
  return trimText(text).length;
}

export function InstructionStep({
  original,
  instruction,
  onInstruction,
  pending,
  problem,
  fieldProblem,
  conflict,
  running,
  note,
  prompt,
  onCancel,
}: {
  original: string;
  instruction: string;
  onInstruction: (text: string) => void;
  pending: boolean;
  problem: string | null;
  fieldProblem: string | null;
  // the answer to a change of the document, or to a run already going
  conflict: ReactNode;
  running: ReactNode;
  note: string | null;
  // the question about closing, which takes the place of the buttons
  prompt: ReactNode;
  onCancel: () => void;
}) {
  const countId = useId();
  const errorId = useId();
  const length = instructionLength(instruction);
  const tooLong = length > INSTRUCTION_MAX;
  const ready = length > 0 && !tooLong && !pending && conflict === null;
  return (
    <>
      <h3 className="revise-step">What should change?</h3>
      <p className="muted revise-lead">
        Claude proposes new text for these lines. Nothing is written until you apply it.
      </p>
      <pre className="revise-original" role="region" tabIndex={0} aria-label="Lines to change">
        {original}
      </pre>
      <label className="field">
        <span>Instruction</span>
        <Input
          multiline
          rows={5}
          autoFocus
          value={instruction}
          aria-invalid={fieldProblem === null && !tooLong ? undefined : true}
          aria-describedby={`${countId}${fieldProblem === null ? '' : ` ${errorId}`}`}
          placeholder="For example: make this shorter and keep the headings."
          onChange={onInstruction}
        />
      </label>
      <p id={countId} className={tooLong ? 'form-error revise-count' : 'muted revise-count'}>
        {String(length)} / {String(INSTRUCTION_MAX)}
      </p>
      <FieldError id={errorId} message={fieldProblem ?? undefined} />
      <FormError message={problem} />
      {running}
      {note !== null && (
        <p className="muted revise-note" role="status">
          {note}
        </p>
      )}
      {conflict}
      {prompt ?? (
        <div className="actions">
          <Button type="submit" variant="primary" disabled={!ready}>
            Start
          </Button>
          <Button type="button" disabled={pending} onClick={onCancel}>
            Cancel
          </Button>
        </div>
      )}
    </>
  );
}

export function LoadingStep({ onClose }: { onClose: () => void }) {
  return (
    <>
      <StepHeading>Loading the revision...</StepHeading>
      <div className="actions">
        <Button type="button" onClick={onClose}>
          Close
        </Button>
      </div>
    </>
  );
}

export function LoadFailedStep({ onRetry, onClose }: { onRetry: () => void; onClose: () => void }) {
  return (
    <>
      <StepHeading>Change with Claude</StepHeading>
      <Alert tone="danger" title="Could not load the revision." onRetry={onRetry} />
      <div className="actions">
        <Button type="button" onClick={onClose}>
          Close
        </Button>
      </div>
    </>
  );
}

export function WaitingStep({
  since,
  kept,
  pending,
  problem,
  prompt,
  onCancel,
  onClose,
}: {
  since: number;
  // whether this browser keeps the revision for a reload
  kept: boolean;
  pending: boolean;
  problem: string | null;
  // the question about closing, which takes the place of the buttons
  prompt: ReactNode;
  onCancel: () => void;
  onClose: () => void;
}) {
  return (
    <>
      <StepHeading>Claude is rewriting these lines...</StepHeading>
      <p className="revise-elapsed">
        Elapsed <Elapsed since={since} />. This can take up to 5 minutes.
      </p>
      <p className="muted revise-lead">
        {kept
          ? 'If you close this window, Claude keeps working. Reloading the page brings the window back here.'
          : 'This revision is too large to come back after a reload. Keep this page open until it is done.'}
      </p>
      <FormError message={problem} />
      {prompt ?? (
        <div className="actions">
          <Button type="button" disabled={pending} onClick={onCancel}>
            Cancel
          </Button>
          <Button type="button" variant="ghost" disabled={pending} onClick={onClose}>
            Close
          </Button>
        </div>
      )}
    </>
  );
}

export function FailedStep({
  message,
  onRetry,
  onClose,
}: {
  message: string;
  onRetry: () => void;
  onClose: () => void;
}) {
  return (
    <>
      <StepHeading>Change with Claude</StepHeading>
      <Alert tone="danger" title="Claude gave no proposal." onRetry={onRetry}>
        {message}
      </Alert>
      <div className="actions">
        <Button type="button" onClick={onClose}>
          Close
        </Button>
      </div>
    </>
  );
}

export function ReviewStep({
  original,
  proposal,
  onProposal,
  conflict,
  pending,
  problem,
  canApply,
  note,
  prompt,
  onAskAgain,
  onClose,
}: {
  original: string;
  proposal: string;
  onProposal: (text: string) => void;
  // the answer to a change of the document
  conflict: ReactNode;
  pending: boolean;
  problem: string | null;
  canApply: boolean;
  note: string | null;
  prompt: ReactNode;
  onAskAgain: () => void;
  onClose: () => void;
}) {
  return (
    <>
      <StepHeading>Review the proposal</StepHeading>
      <p className="muted revise-lead">
        Compare it with the original and change the text if you like. The document changes when you
        apply it.
      </p>
      <LineDiffView original={original} proposal={proposal} />
      <label className="field">
        <span>Proposal</span>
        <Input multiline rows={10} value={proposal} disabled={pending} onChange={onProposal} />
      </label>
      {note !== null && (
        <p className="muted revise-note" role="status">
          {note}
        </p>
      )}
      <FormError message={problem} />
      {conflict}
      {prompt ?? (
        <div className="actions">
          <Button type="submit" variant="primary" disabled={!canApply || pending}>
            Apply
          </Button>
          <Button type="button" disabled={pending} onClick={onAskAgain}>
            Ask again
          </Button>
          <Button type="button" variant="ghost" disabled={pending} onClick={onClose}>
            Close
          </Button>
        </div>
      )}
    </>
  );
}

// The question when the window closes while Claude still works.
export function RunningPrompt({
  pending,
  onStop,
  onKeep,
}: {
  pending: boolean;
  onStop: () => void;
  onKeep: () => void;
}) {
  const question = useId();
  return (
    <div role="group" aria-labelledby={question} className="actions">
      <span id={question}>Claude is still working. Stop it, or let it keep running?</span>
      <Button type="button" variant="danger" disabled={pending} onClick={onStop}>
        Stop the run
      </Button>
      <Button type="button" autoFocus onClick={onKeep}>
        Keep it running
      </Button>
    </div>
  );
}
