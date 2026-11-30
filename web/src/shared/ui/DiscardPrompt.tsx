import { Button, PlainButton } from './Button';

// Asks before typed input is thrown away; keeping it is the focused choice.
export function DiscardPrompt({
  onDiscard,
  onKeep,
  plain = false,
}: {
  onDiscard: () => void;
  onKeep: () => void;
  // no theme code: the slot Button stays out
  plain?: boolean;
}) {
  const Action = plain ? PlainButton : Button;
  return (
    <div role="alertdialog" aria-label="Discard input" className="actions">
      <span>Discard the input?</span>
      <Action type="button" variant="danger" onClick={onDiscard}>
        Discard
      </Action>
      <Action type="button" autoFocus onClick={onKeep}>
        Keep editing
      </Action>
    </div>
  );
}
