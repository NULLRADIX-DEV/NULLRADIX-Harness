import { useEffect, useId, useRef, type ReactNode } from 'react';
import { Alert } from '../../shared/ui/Alert';
import { Button } from '../../shared/ui/Button';
import { FieldError, FormError } from '../../shared/ui/FormError';
import { Input } from '../../shared/ui/Input';
import { Elapsed } from '../runs/RunningRow';
import { TEXT_MAX, trimText } from './draftModel';
import type { DraftDocument } from './draftStore';
import './ticketDrafts.css';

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

// A run from a document is about to start: nothing to type, so only the wait shows.
export function StartingStep({ title, onClose }: { title: string; onClose: () => void }) {
  return (
    <>
      <StepHeading>Starting...</StepHeading>
      <p className="muted draft-elapsed">Claude is about to read {title}.</p>
      <div className="actions">
        <Button type="button" onClick={onClose}>
          Close
        </Button>
      </div>
    </>
  );
}

// A draft of another document or a text is running: the person may open that one instead.
export function BusyStep({
  other,
  onOpen,
  onClose,
}: {
  other: DraftDocument | null;
  onOpen: () => void;
  onClose: () => void;
}) {
  return (
    <>
      <StepHeading>A draft is already being written</StepHeading>
      <p className="draft-elapsed">
        {other === null
          ? 'Tickets from a text are being written for this board.'
          : `Tickets for ${other.title} are being written for this board.`}{' '}
        Only one draft runs at a time.
      </p>
      <div className="actions">
        <Button type="button" variant="primary" onClick={onOpen}>
          Open that draft
        </Button>
        <Button type="button" onClick={onClose}>
          Close
        </Button>
      </div>
    </>
  );
}

export function LoadFailedStep({
  title = 'Tickets from text',
  onRetry,
  onClose,
}: {
  title?: string;
  onRetry: () => void;
  onClose: () => void;
}) {
  return (
    <>
      <StepHeading>{title}</StepHeading>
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
  heading = 'Writing tickets...',
  since,
  fromDocument = false,
  pending,
  problem,
  onCancel,
  onDiscard,
}: {
  heading?: string;
  since: number;
  // a document has no text to go back to, so Cancel is the only way out
  fromDocument?: boolean;
  pending: boolean;
  problem: string | null;
  onCancel: () => void;
  onDiscard: () => void;
}) {
  return (
    <>
      <StepHeading>{heading}</StepHeading>
      <p className="muted draft-elapsed">
        Claude is reading the {fromDocument ? 'document' : 'description'}. Elapsed{' '}
        <Elapsed since={since} />
      </p>
      <FormError message={problem} />
      <div className="actions">
        <Button type="button" disabled={pending} onClick={onCancel}>
          Cancel
        </Button>
        {!fromDocument && (
          <Button type="button" variant="ghost" disabled={pending} onClick={onDiscard}>
            Discard
          </Button>
        )}
      </div>
    </>
  );
}

export function FailedStep({
  summary = 'No tickets were written.',
  message,
  onRetry,
  onClose,
}: {
  summary?: string;
  message: string;
  onRetry: () => void;
  onClose: () => void;
}) {
  return (
    <>
      <StepHeading>The draft failed</StepHeading>
      <Alert tone="danger" title={summary} onRetry={onRetry}>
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
