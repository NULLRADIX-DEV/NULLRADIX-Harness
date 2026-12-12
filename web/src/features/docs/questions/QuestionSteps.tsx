import { Button } from '../../../shared/ui/Button';
import { StepHeading } from '../../ticketDrafts/DraftSteps';

// A search of the board is already running: the person may follow that one instead.
export function BusyStep({
  title,
  onOpen,
  onClose,
}: {
  title: string;
  onOpen: () => void;
  onClose: () => void;
}) {
  return (
    <>
      <StepHeading>A search is already running</StepHeading>
      <p className="draft-elapsed">
        Claude is looking for open questions in {title}. Only one search runs at a time.
      </p>
      <div className="actions">
        <Button type="button" variant="primary" onClick={onOpen}>
          Open that search
        </Button>
        <Button type="button" onClick={onClose}>
          Close
        </Button>
      </div>
    </>
  );
}
