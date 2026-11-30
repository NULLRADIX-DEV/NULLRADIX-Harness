import type { ShellProps } from '@nullradix/theme-sdk';
import { ManageBoardsButton } from '../../features/board/ManageBoardsButton';
import { useStoredOpen } from '../../shared/lib/useStoredOpen';
import { BrandMark } from '../../shared/ui/BrandMark';
import { SidebarIcon } from '../../shared/ui/icons';
import { SIDEBAR_STORAGE_KEY, SidebarCollapsedContext, useSidebarShortcut } from './sidebar';

const SHORTCUT = 'Ctrl+B';

// The built-in shell: sidebar with the status dot, brand and navigation, then the content.
export function DefaultShell({ nav, content, parts }: ShellProps) {
  const [expanded, toggle] = useStoredOpen(SIDEBAR_STORAGE_KEY);
  const collapsed = !expanded;
  useSidebarShortcut(toggle);
  const action = collapsed ? 'Expand sidebar' : 'Collapse sidebar';
  return (
    <SidebarCollapsedContext value={collapsed}>
      <aside className={collapsed ? 'shell-sidebar collapsed' : 'shell-sidebar'}>
        <header className="shell-dock">
          <div className="dock-row">
            {parts.status}
            {collapsed ? (
              <span className="shell-brand">
                <BrandMark />
                <span className="visually-hidden">NULLRADIX</span>
              </span>
            ) : (
              <span className="shell-brand">NULLRADIX</span>
            )}
          </div>
        </header>
        <nav className="nav" aria-label="Main navigation">
          {nav}
        </nav>
        <div className="shell-actions">
          <ManageBoardsButton iconOnly={collapsed} />
        </div>
        <footer className="shell-foot">
          <button
            type="button"
            className="btn ghost sidebar-toggle"
            aria-label={action}
            aria-keyshortcuts="Control+B Meta+B"
            title={`${action} (${SHORTCUT})`}
            onClick={toggle}
          >
            <SidebarIcon />
            {!collapsed && <span className="nav-label">Collapse</span>}
          </button>
        </footer>
      </aside>
      {content}
    </SidebarCollapsedContext>
  );
}
