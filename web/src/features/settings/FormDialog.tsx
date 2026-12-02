import { useId, useRef, useState, type ReactNode } from 'react';
import { Button, PlainButton } from '../../shared/ui/Button';
import { DiscardPrompt } from '../../shared/ui/DiscardPrompt';
import '../board/board.css';
import { Dialog } from '../../shared/ui/Dialog';
import { useUnsavedChanges } from './unsaved';
import './settings.css';

export interface FormDialogProps {
  title: string;
  hint?: ReactNode;
  submitLabel: string;
  // false keeps the submit button off, such as for an empty or unchanged form
  ready: boolean;
  pending: boolean;
  // typed input not sent yet; closing then asks first
  dirty?: boolean;
  // a confirmation of something lost for good: Cancel takes the focus
  danger?: boolean;
  wide?: boolean;
  // the inside never goes through the slot Dialog of a theme
  plain?: boolean;
  onSubmit: () => void;
  onClose: () => void;
  // another way to finish the form, shown next to the submit button
  secondary?: { label: string; ready: boolean; onClick: () => void };
  children?: ReactNode;
}

// A create, edit or confirm form of the settings over the page.
export function FormDialog({
  title,
  hint,
  submitLabel,
  ready,
  pending,
  dirty = false,
  danger = false,
  wide = false,
  plain = false,
  onSubmit,
  onClose,
  secondary,
  children,
}: FormDialogProps) {
  const titleId = useId();
  const hintId = useId();
  const [asking, setAsking] = useState(false);
  const head = useRef<HTMLElement>(null);
  // a plain dialog stays usable whatever the theme does to the slot Button
  const Action = plain ? PlainButton : Button;
  useUnsavedChanges(dirty);

  // the button of the discard question goes away with it: the focus returns into the form
  function keepEditing() {
    setAsking(false);
    const form = head.current?.closest('form');
    (form?.querySelector<HTMLElement>('input, select, textarea') ?? form)?.focus();
  }

  function cancel() {
    if (pending) return;
    if (dirty) setAsking(true);
    else onClose();
  }

  return (
    <Dialog
      labelledBy={titleId}
      {...(hint === undefined ? {} : { describedBy: hintId })}
      role={danger ? 'alertdialog' : 'dialog'}
      className={`panel ${wide ? 'db-modal' : 'db-dialog'} form-dialog`}
      plain={plain}
      onBackdrop={cancel}
      onEscape={() => {
        if (asking) keepEditing();
        else cancel();
      }}
      onSubmit={(event) => {
        event.preventDefault();
        // Enter while the discard question shows answers nothing
        if (ready && !pending && !asking) onSubmit();
      }}
    >
      <header ref={head} className="form-dialog-head">
        <h2 id={titleId}>{title}</h2>
        {hint !== undefined && (
          <p id={hintId} className="muted">
            {hint}
          </p>
        )}
      </header>
      {children}
      {asking ? (
        <DiscardPrompt plain={plain} onDiscard={onClose} onKeep={keepEditing} />
      ) : (
        <div className="actions form-dialog-actions">
          <Action
            type="submit"
            variant={danger ? 'danger' : 'primary'}
            disabled={!ready || pending}
          >
            {submitLabel}
          </Action>
          {secondary && (
            <Action
              type="button"
              disabled={!secondary.ready || pending}
              onClick={secondary.onClick}
            >
              {secondary.label}
            </Action>
          )}
          <Action type="button" disabled={pending} autoFocus={danger} onClick={cancel}>
            Cancel
          </Action>
        </div>
      )}
    </Dialog>
  );
}
