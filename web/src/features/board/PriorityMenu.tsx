import { createPortal } from 'react-dom';
import type { BadgeTone } from '../../shared/ui/Badge';
import { PRIORITIES, PRIORITY_LABELS } from '../tickets/labels';
import type { Priority } from '../tickets/queries';
import { usePopupMenu } from './usePopupMenu';

// The priority badge as a button opening the four priorities; arrows move, Escape closes.
export function PriorityMenu({
  priority,
  tone,
  cardKey,
  onPick,
}: {
  priority: Priority;
  tone: BadgeTone;
  cardKey: string;
  onPick: (priority: Priority) => void;
}) {
  const { open, place, trigger, popup, toggle, close, onKeyDown } = usePopupMenu();

  return (
    <>
      <button
        ref={trigger}
        type="button"
        className={`badge ${tone === 'neutral' ? '' : tone} prio-${priority} card-prio`}
        aria-haspopup="menu"
        aria-expanded={open}
        aria-label={`Priority ${PRIORITY_LABELS[priority]}, change`}
        onClick={(event) => {
          event.stopPropagation();
          toggle();
        }}
      >
        {PRIORITY_LABELS[priority]}
      </button>
      {open &&
        createPortal(
          <div
            ref={popup}
            className="menu db-prio-menu"
            role="menu"
            aria-label={`Priority of ${cardKey}`}
            style={place ?? { visibility: 'hidden' }}
            onKeyDown={onKeyDown}
            onClick={(event) => {
              event.stopPropagation();
            }}
          >
            {PRIORITIES.map((each) => (
              <button
                key={each}
                type="button"
                role="menuitemradio"
                aria-checked={each === priority}
                className="btn"
                onClick={() => {
                  close(true);
                  if (each !== priority) onPick(each);
                }}
              >
                {PRIORITY_LABELS[each]}
              </button>
            ))}
          </div>,
          document.body,
        )}
    </>
  );
}
