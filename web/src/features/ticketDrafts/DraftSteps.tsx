import { useEffect, useId, useRef, type ReactNode } from 'react';
import { Alert } from '../../shared/ui/Alert';
import { Button } from '../../shared/ui/Button';
import { FieldError, FormError } from '../../shared/ui/FormError';
import { Input } from '../../shared/ui/Input';
import { Elapsed } from '../runs/RunningRow';
import { TEXT_MAX, trimText } from './draftModel';

// The heading of a step takes the focus when the step shows, so the keyboard follows the dialog.
export function StepHeading({ children }: { children: ReactNode }) {
  const heading = useRef<HTMLHeadingElement>(null);
  useEffect(() => {
    heading.current?.focus();
  }, []);
  return (
    <h3 ref={heading} tabIndex={-1} className="draft-step">
      {children}
    </h3>
  );
}

// UTF-16 units after trimming, as the daemon counts them.
export function textLength(text: string): number {
  return trimText(text).length;
}

export function TextStep({
  text,
  onText,
  pending,
  problem,
  fieldProblem,
  onCancel,
}: {
  text: string;
  onText: (text: string) => void;
  pending: boolean;
  problem: string | null;
  fieldProblem: string | null;
  onCancel: () => void;
}) {
  const countId = useId();
  const errorId = useId();
  const length = textLength(text);
  const tooLong = length > TEXT_MAX;
  const ready = length > 0 && !tooLong && !pending;
  return (
    <>
      <h3 className="draft-step">Describe the work</h3>
      <label className="field">
        <span>Description</span>
        <Input
          multiline
          rows={10}
          autoFocus
          value={text}
          aria-describedby={`${countId}${fieldProblem === null ? '' : ` ${errorId}`}`}
          placeholder="Describe what should be built. It becomes tickets with acceptance criteria."
          onChange={onText}
        />
      </label>
      <p id={countId} className={tooLong ? 'form-error draft-count' : 'muted draft-count'}>
        {String(length)} / {String(TEXT_MAX)}
      </p>
      <FieldError id={errorId} message={fieldProblem ?? undefined} />
      <FormError message={problem} />
      <div className="actions">
        <Button type="submit" variant="primary" disabled={!ready}>
          Generate tickets
        </Button>
        <Button type="button" disabled={pending} onClick={onCancel}>
          Cancel
        </Button>
      </div>
    </>
  );
}

export function LoadingStep({ onClose }: { onClose: () => void }) {
  return (
    <>
      <StepHeading>Loading the draft...</StepHeading>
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
      <StepHeading>Tickets from text</StepHeading>
      <Alert tone="danger" title="Could not load the draft." onRetry={onRetry} />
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
  pending,
  problem,
  onCancel,
  onDiscard,
}: {
  since: number;
  pending: boolean;
  problem: string | null;
  onCancel: () => void;
  onDiscard: () => void;
}) {
  return (
    <>
      <StepHeading>Writing tickets...</StepHeading>
      <p className="muted draft-elapsed">
        Claude is reading the description. Elapsed <Elapsed since={since} />
      </p>
      <FormError message={problem} />
      <div className="actions">
        <Button type="button" disabled={pending} onClick={onCancel}>
          Cancel
        </Button>
        <Button type="button" variant="ghost" disabled={pending} onClick={onDiscard}>
          Discard
        </Button>
      </div>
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
      <StepHeading>Tickets from text</StepHeading>
      <Alert tone="danger" title="No tickets were written." onRetry={onRetry}>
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
