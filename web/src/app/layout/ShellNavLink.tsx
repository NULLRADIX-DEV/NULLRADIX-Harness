import { useContext } from 'react';
import { NavLink } from 'react-router';
import { NavIcon } from '../../shared/ui/ThemeIcon';
import type { NavItem } from './navigation';
import { SidebarCollapsedContext } from './sidebar';

// A link of the main navigation; in the collapsed sidebar the label turns into a tooltip.
export function ShellNavLink({ id, path, label, Icon }: NavItem) {
  const collapsed = useContext(SidebarCollapsedContext);
  return (
    <NavLink to={path} title={collapsed ? label : undefined}>
      <NavIcon name={id}>
        <Icon />
      </NavIcon>
      <span className={collapsed ? 'nav-label visually-hidden' : 'nav-label'}>{label}</span>
    </NavLink>
  );
}
