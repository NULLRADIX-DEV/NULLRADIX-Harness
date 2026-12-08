import type { ShellProps } from '@nullradix/theme-sdk';
import { useRef } from 'react';
import { ManageBoardsButton } from '../../features/board/ManageBoardsButton';
import { useInterfaceSettings } from '../../shared/lib/interfaceSettings';
import { BrandMark } from '../../shared/ui/BrandMark';
import { SidebarIcon } from '../../shared/ui/icons';
import { RailPill } from './RailPill';
import { UsageDock } from './UsageDock';
import {
  RailPillContext,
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
  const { railHover, claudeUsage } = useInterfaceSettings();
  const aside = useRef<HTMLElement>(null);
  const liquid = collapsed && railHover === 'liquid';
  const action = collapsed ? 'Expand sidebar' : 'Collapse sidebar';
  const classes = ['shell-sidebar', collapsed && 'collapsed', liquid && 'rail-liquid'];
  return (
    <SidebarCollapsedContext value={collapsed}>
      <RailPillContext value={liquid}>
        <aside ref={aside} className={classes.filter(Boolean).join(' ')}>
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
          {(canCollapse || claudeUsage) && (
            <footer className="shell-foot">
              {canCollapse && (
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
                  <span className="nav-label">{collapsed ? 'Expand' : 'Collapse'}</span>
                </button>
              )}
              {claudeUsage && <UsageDock />}
            </footer>
          )}
          {liquid && <RailPill rail={aside} />}
        </aside>
        {content}
      </RailPillContext>
    </SidebarCollapsedContext>
  );
}
