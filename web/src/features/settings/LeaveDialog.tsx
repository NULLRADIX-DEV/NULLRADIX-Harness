import { useId } from 'react';
import '../board/board.css';
import { Modal } from '../board/Modal';

// Asks before unsent edits are dropped; plain, never a slot, never a native dialog.
export function LeaveDialog({
  message,
  onStay,
  onLeave,
}: {
  message: string;
  onStay: () => void;
  onLeave: () => void;
}) {
  const titleId = useId();
  const descriptionId = useId();
  return (
    <Modal
      labelledBy={titleId}
      describedBy={descriptionId}
      role="alertdialog"
      className="panel db-dialog"
      plain
      onEscape={onStay}
      onSubmit={(event) => {
        event.preventDefault();
        onLeave();
      }}
    >
      <strong id={titleId}>Leave without saving?</strong>
      <p id={descriptionId}>{message}</p>
      <div className="actions">
        <button type="button" className="btn primary" onClick={onStay}>
          Stay
        </button>
        <button type="submit" className="btn">
          Leave
        </button>
      </div>
    </Modal>
  );
}
