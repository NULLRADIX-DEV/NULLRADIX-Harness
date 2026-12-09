import { useSetupGuide } from '../../features/setup/useSetupGuide';
import { SETUP_NAV_ITEM } from './navigation';
import { NavEntry } from './ShellNavLink';

// The sidebar entry of the get started guide, with the number of steps still to do.
export function SetupNavLink() {
  const { visible, open } = useSetupGuide();
  if (!visible) return null;
  const badge = {
    text: String(open),
    description: `${String(open)} ${open === 1 ? 'step' : 'steps'} to do`,
  };
  return <NavEntry {...SETUP_NAV_ITEM} badge={badge} />;
}
