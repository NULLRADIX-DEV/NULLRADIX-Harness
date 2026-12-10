import { Button, PlainButton } from './Button';

// Asks before typed input is thrown away; keeping it is the focused choice.
export function DiscardPrompt({
  onDiscard,
  onKeep,
  plain = false,
  message = 'Discard the input?',
  label = 'Discard input',
}: {
  onDiscard: () => void;
  onKeep: () => void;
  // no theme code: the slot Button stays out
  plain?: boolean;
  // the question, and the name of the prompt for a screen reader
  message?: string;
  label?: string;
}) {
  const Action = plain ? PlainButton : Button;
  return (
    <div role="alertdialog" aria-label={label} className="actions">
      <span>{message}</span>
      <Action type="button" variant="danger" onClick={onDiscard}>
        Discard
      </Action>
      <Action type="button" autoFocus onClick={onKeep}>
        Keep editing
      </Action>
    </div>
  );
}
