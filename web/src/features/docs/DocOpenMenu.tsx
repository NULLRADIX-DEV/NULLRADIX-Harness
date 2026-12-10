import { createPortal } from 'react-dom';
import {
  DocOpenUnavailableError,
  canOpenDoc,
  openDoc,
  type DocTarget,
} from '../../shared/lib/desktop';
import { StrokeIcon } from '../../shared/ui/icons';
import { useToast } from '../../shared/ui/Toast';
import { Tooltip } from '../../shared/ui/Tooltip';
import { usePopupMenu } from '../board/usePopupMenu';

const PLACES: readonly { target: DocTarget; label: string }[] = [
  { target: 'code', label: 'Open in VS Code' },
  { target: 'folder', label: 'Show in file manager' },
];

const LABEL = 'Open the document in another program';

// What the menu needs to name the document to the desktop shell, and to stay away once it cannot.
export interface DocOpener {
  projectId: string;
  boardId: string;
  // false after the shell turned a call down: it will not take another in this visit
  available: boolean;
  onUnavailable: () => void;
}

// Opens the document in VS Code or shows it in the file manager; only the desktop app can.
export function DocOpenMenu({ opener, path }: { opener: DocOpener; path: string }) {
  const { open, place, trigger, popup, toggle, close, onKeyDown } = usePopupMenu();
  const toast = useToast();
  if (!opener.available || !canOpenDoc()) return null;

  function choose(target: DocTarget) {
    close(true);
    openDoc(opener.projectId, opener.boardId, path, target).catch((error: unknown) => {
      if (error instanceof DocOpenUnavailableError) opener.onUnavailable();
      toast({
        message: error instanceof Error ? error.message : String(error),
        tone: 'danger',
      });
    });
  }

  return (
    <>
      <Tooltip label={LABEL}>
        <button
          ref={trigger}
          type="button"
          className="btn action-icon docs-open-button"
          aria-haspopup="menu"
          aria-expanded={open}
          aria-label={LABEL}
          onClick={toggle}
        >
          <StrokeIcon>
            <path d="M14 4h6v6M20 4l-9 9M18 14v5a1 1 0 0 1-1 1H5a1 1 0 0 1-1-1V7a1 1 0 0 1 1-1h5" />
          </StrokeIcon>
        </button>
      </Tooltip>
      {open &&
        createPortal(
          <div
            ref={popup}
            className="menu docs-open-menu"
            role="menu"
            aria-label={LABEL}
            style={place ?? { visibility: 'hidden' }}
            onKeyDown={onKeyDown}
          >
            {PLACES.map(({ target, label }) => (
              <button
                key={target}
                type="button"
                role="menuitem"
                className="btn"
                onClick={() => {
                  choose(target);
                }}
              >
                {label}
              </button>
            ))}
          </div>,
          document.body,
        )}
    </>
  );
}
