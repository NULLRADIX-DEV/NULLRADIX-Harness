import { createPortal } from 'react-dom';
import { StrokeIcon } from '../../shared/ui/icons';
import type { DoneGrouping } from './doneSections';
import { usePopupMenu } from './usePopupMenu';

const GROUPINGS: readonly { value: DoneGrouping; label: string }[] = [
  { value: 'time', label: 'Time' },
  { value: 'spec', label: 'Spec' },
];

// The options of the done column: how it groups, and whether archived cards show.
export function DoneColumnMenu({
  grouping,
  onGrouping,
  archivable,
  filtering,
  showArchived,
  onShowArchived,
}: {
  grouping: DoneGrouping;
  onGrouping: (grouping: DoneGrouping) => void;
  // how many done cards the archive rule applies to
  archivable: number;
  // a board filter shows archived cards already
  filtering: boolean;
  showArchived: boolean;
  onShowArchived: (show: boolean) => void;
}) {
  const { open, place, trigger, popup, toggle, close, onKeyDown } = usePopupMenu();

  return (
    <>
      <button
        ref={trigger}
        type="button"
        className="db-column-menu-button"
        aria-haspopup="menu"
        aria-expanded={open}
        aria-label="Done column options"
        onClick={toggle}
      >
        <StrokeIcon>
          <circle cx="5" cy="12" r="1.2" />
          <circle cx="12" cy="12" r="1.2" />
          <circle cx="19" cy="12" r="1.2" />
        </StrokeIcon>
      </button>
      {open &&
        createPortal(
          <div
            ref={popup}
            className="menu db-column-menu"
            role="menu"
            aria-label="Done column options"
            style={place ?? { visibility: 'hidden' }}
            onKeyDown={onKeyDown}
          >
            <div role="group" aria-label="Group by">
              <div className="db-column-menu-heading" aria-hidden="true">
                Group by
              </div>
              {GROUPINGS.map(({ value, label }) => (
                <button
                  key={value}
                  type="button"
                  role="menuitemradio"
                  aria-checked={grouping === value}
                  className="btn"
                  onClick={() => {
                    close(true);
                    if (value !== grouping) onGrouping(value);
                  }}
                >
                  {label}
                </button>
              ))}
            </div>
            {archivable > 0 && !filtering && (
              <button
                type="button"
                role="menuitemcheckbox"
                aria-checked={showArchived}
                className="btn"
                onClick={() => {
                  close(true);
                  onShowArchived(!showArchived);
                }}
              >
                {showArchived ? 'Show archived' : `Show archived (${String(archivable)})`}
              </button>
            )}
          </div>,
          document.body,
        )}
    </>
  );
}
