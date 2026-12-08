import { useContext, useId } from 'react';
import { NavLink } from 'react-router';
import { Badge } from '../../shared/ui/Badge';
import { NavIcon } from '../../shared/ui/ThemeIcon';
import { formatCount, useNavCount } from './navCounts';
import type { NavItem } from './navigation';
import { RailPillContext, SidebarCollapsedContext } from './sidebar';

// A link of the main navigation; collapsed, the label turns into a tooltip or the pill.
export function ShellNavLink({ id, path, label, Icon }: NavItem) {
  const collapsed = useContext(SidebarCollapsedContext);
  const pill = useContext(RailPillContext);
  const count = useNavCount(id);
  const countId = useId();
  return (
    <>
      <NavLink
        to={path}
        title={collapsed && !pill ? label : undefined}
        aria-describedby={count > 0 ? countId : undefined}
      >
        <NavIcon name={id}>
          <Icon />
        </NavIcon>
        <span className="nav-label">{label}</span>
        {count > 0 && (
          <>
            <Badge size="sm" tone="accent" className="nav-count" aria-hidden="true">
              {formatCount(count)}
            </Badge>
            <span className="nav-dot" aria-hidden="true" />
          </>
        )}
      </NavLink>
      {count > 0 && (
        <span id={countId} hidden>
          {`${String(count)} waiting`}
        </span>
      )}
    </>
  );
}
