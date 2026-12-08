import { useContext, useState } from 'react';
import { RailPillContext } from '../../app/layout/sidebar';
import { EditIcon } from '../../shared/ui/icons';
import { Button } from '../../shared/ui/Button';
import { BoardManagerDialog } from './BoardManagerDialog';

// The way into the board manager from every page: the pencil next to the board switcher.
export function ManageBoardsButton({ iconOnly = false }: { iconOnly?: boolean }) {
  const [open, setOpen] = useState(false);
  // in the sidebar the pill names the button; the icon next to the board switcher keeps its title
  const pill = useContext(RailPillContext) && !iconOnly;
  return (
    <>
      <Button
        variant="ghost"
        className="manage-boards"
        {...(pill ? {} : { title: 'Manage boards' })}
        {...(iconOnly ? { 'aria-label': 'Manage boards' } : {})}
        onClick={() => {
          setOpen(true);
        }}
      >
        <EditIcon />
        {!iconOnly && <span className="nav-label">Manage boards</span>}
      </Button>
      {open && (
        <BoardManagerDialog
          onClose={() => {
            setOpen(false);
          }}
        />
      )}
    </>
  );
}
