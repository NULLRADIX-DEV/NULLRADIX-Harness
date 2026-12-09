import { useSetupGuide } from '../../features/setup/useSetupGuide';
import { SETUP_NAV_ITEM } from './navigation';
import { NavEntry } from './ShellNavLink';

// The sidebar entry of the get started guide, with the steps done so far.
export function SetupNavLink() {
  const { visible, finished, total } = useSetupGuide();
  if (!visible) return null;
  const badge = {
    text: `${String(finished)}/${String(total)}`,
    description: `${String(finished)} of ${String(total)} steps done`,
  };
  return <NavEntry {...SETUP_NAV_ITEM} badge={badge} />;
}
