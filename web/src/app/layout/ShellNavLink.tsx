import { useContext, useId } from 'react';
import { NavLink } from 'react-router';
import { Badge } from '../../shared/ui/Badge';
import { NavIcon } from '../../shared/ui/ThemeIcon';
import { formatCount, useNavCount } from './navCounts';
import type { NavItem } from './navigation';
import { RailPillContext, SidebarCollapsedContext } from './sidebar';

export interface NavBadge {
  text: string;
  // read out with the link, which keeps its own name
  description: string;
}

// A link of the main navigation; collapsed, the label turns into a tooltip or the pill.
export function NavEntry({ id, path, label, Icon, badge }: NavItem & { badge?: NavBadge }) {
  const collapsed = useContext(SidebarCollapsedContext);
  const pill = useContext(RailPillContext);
  const countId = useId();
  return (
    <>
      <NavLink
        to={path}
        title={collapsed && !pill ? label : undefined}
        aria-describedby={badge ? countId : undefined}
      >
        <NavIcon name={id}>
          <Icon />
        </NavIcon>
        <span className="nav-label">{label}</span>
        {badge && (
          <>
            <Badge size="sm" tone="accent" className="nav-count" aria-hidden="true">
              {badge.text}
            </Badge>
            <span className="nav-dot" aria-hidden="true" />
          </>
        )}
      </NavLink>
      {badge && (
        <span id={countId} hidden>
          {badge.description}
        </span>
      )}
    </>
  );
}

// A link with the count of what waits behind it.
export function ShellNavLink(item: NavItem) {
  const count = useNavCount(item.id);
  const badge = { text: formatCount(count), description: `${String(count)} waiting` };
  return <NavEntry {...item} {...(count > 0 && { badge })} />;
}
