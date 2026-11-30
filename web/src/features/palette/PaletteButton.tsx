import { useContext } from 'react';
import { SearchIcon } from '../../shared/ui/icons';
import { NavIcon } from '../../shared/ui/ThemeIcon';
import { OpenPaletteContext } from './shortcut';
import './palette.css';

// The way into the command palette from the sidebar; Ctrl+K opens it too.
export function PaletteButton() {
  const open = useContext(OpenPaletteContext);
  return (
    <button
      type="button"
      className="btn ghost palette-button"
      aria-haspopup="dialog"
      aria-keyshortcuts="Control+K Meta+K"
      title="Search boards, tickets, settings and actions"
      onClick={open}
    >
      <NavIcon name="search">
        <SearchIcon />
      </NavIcon>
      <span className="nav-label">Search</span>
      <kbd className="palette-kbd" aria-hidden="true">
        Ctrl K
      </kbd>
    </button>
  );
}
