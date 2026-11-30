import type { ShellProps } from '@nullradix/theme-sdk';
import { ManageBoardsButton } from '../../features/board/ManageBoardsButton';
import { BrandMark } from '../../shared/ui/BrandMark';
import { SidebarIcon } from '../../shared/ui/icons';
import {
  SidebarCollapsedContext,
  sidebarShortcutKeys,
  sidebarShortcutLabel,
  useSidebarCollapse,
  useSidebarShortcut,
} from './sidebar';

// The built-in shell: sidebar with the status dot, brand and navigation, then the content.
export function DefaultShell({ nav, content, parts }: ShellProps) {
  const { collapsed, canCollapse, toggle } = useSidebarCollapse();
  useSidebarShortcut(toggle, canCollapse);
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
          {parts.search}
          <ManageBoardsButton />
        </div>
        {canCollapse && (
          <footer className="shell-foot">
            <button
              type="button"
              className="btn ghost sidebar-toggle"
              aria-label={action}
              aria-expanded={!collapsed}
              aria-keyshortcuts={sidebarShortcutKeys()}
              title={`${action} (${sidebarShortcutLabel()})`}
              onClick={toggle}
            >
              <SidebarIcon collapsed={collapsed} />
              <span className="nav-label">Collapse</span>
            </button>
          </footer>
        )}
      </aside>
      {content}
    </SidebarCollapsedContext>
  );
}
