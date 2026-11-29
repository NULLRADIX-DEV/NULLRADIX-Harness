import { Button } from './Button';

// Asks before typed input is thrown away; keeping it is the focused choice.
export function DiscardPrompt({
  onDiscard,
  onKeep,
}: {
  onDiscard: () => void;
  onKeep: () => void;
}) {
  return (
    <div role="alertdialog" aria-label="Discard input" className="actions">
      <span>Discard the input?</span>
      <Button type="button" variant="danger" onClick={onDiscard}>
        Discard
      </Button>
      <Button type="button" autoFocus onClick={onKeep}>
        Keep editing
      </Button>
    </div>
  );
}
