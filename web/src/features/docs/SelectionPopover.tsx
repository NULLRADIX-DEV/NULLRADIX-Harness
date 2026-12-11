import { useEffect, type RefObject } from 'react';
import { createPortal } from 'react-dom';
import { Button } from '../../shared/ui/Button';
import { ClaudeIcon, CommentIcon, EditIcon } from '../../shared/ui/icons';
import { POPOVER_CLASS } from '../../shared/ui/popover';
import { ThemeIcon } from '../../shared/ui/ThemeIcon';
import type { Anchor } from './docSelection';

// The room the popover needs above its anchor, so it stays inside the window.
const HEIGHT = 48;

// The actions for the selected text above it; there is nothing to show when none is on offer.
export function SelectionPopover({
  anchor,
  article,
  onEdit,
  onRevise,
  onComment,
  onClose,
}: {
  anchor: Anchor;
  // a press inside the document makes a new selection, so it does not close the popover
  article: RefObject<HTMLElement | null>;
  // left out where the document or the selection cannot be edited
  onEdit?: (() => void) | undefined;
  onRevise?: (() => void) | undefined;
  onComment?: (() => void) | undefined;
  onClose: () => void;
}) {
  useEffect(() => {
    function onKey(event: KeyboardEvent) {
      if (event.key === 'Escape') onClose();
    }
    function onPress(event: PointerEvent) {
      const inside = event.target instanceof Node && article.current?.contains(event.target);
      const own = event
        .composedPath()
        .some((node) => node instanceof Element && node.classList.contains('docs-popover'));
      if (!inside && !own) onClose();
    }
    document.addEventListener('keydown', onKey);
    document.addEventListener('pointerdown', onPress);
    // the window moves under a fixed popover
    document.addEventListener('scroll', onClose, true);
    return () => {
      document.removeEventListener('keydown', onKey);
      document.removeEventListener('pointerdown', onPress);
      document.removeEventListener('scroll', onClose, true);
    };
  }, [article, onClose]);

  if (onEdit === undefined && onRevise === undefined && onComment === undefined) return null;
  return createPortal(
    <div
      role="toolbar"
      aria-label="Selection"
      className={`docs-popover ${POPOVER_CLASS}`}
      style={{
        top: Math.max(anchor.top, HEIGHT),
        left: Math.min(Math.max(anchor.left, 60), window.innerWidth - 60),
      }}
      onMouseDown={(event) => {
        // the selection stays while a button is pressed
        event.preventDefault();
      }}
    >
      {onEdit !== undefined && (
        <Button type="button" className="small" onClick={onEdit}>
          <ThemeIcon name="edit">
            <EditIcon />
          </ThemeIcon>
          Edit
        </Button>
      )}
      {onRevise !== undefined && (
        <Button type="button" className="small" onClick={onRevise}>
          <ClaudeIcon />
          Change with Claude
        </Button>
      )}
      {onComment !== undefined && (
        <Button type="button" className="small" onClick={onComment}>
          <ThemeIcon name="comment">
            <CommentIcon />
          </ThemeIcon>
          Comment
        </Button>
      )}
    </div>,
    document.body,
  );
}
