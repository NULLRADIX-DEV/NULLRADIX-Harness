import { useContext } from 'react';
import { SearchIcon } from '../../shared/ui/icons';
import { NavIcon } from '../../shared/ui/ThemeIcon';
import { OpenPaletteContext, shortcutKeys, shortcutLabel } from './shortcut';
import './palette.css';

// The way into the command palette from the sidebar; the shortcut opens it too.
export function PaletteButton() {
  const open = useContext(OpenPaletteContext);
  return (
    <button
      type="button"
      className="btn ghost palette-button"
      aria-haspopup="dialog"
      aria-keyshortcuts={shortcutKeys()}
      title="Search boards, tickets, settings and actions"
      onClick={open}
    >
      <NavIcon name="search">
        <SearchIcon />
      </NavIcon>
      <span className="nav-label">Search</span>
      <kbd className="palette-kbd" aria-hidden="true">
        {shortcutLabel()}
      </kbd>
    </button>
  );
}
