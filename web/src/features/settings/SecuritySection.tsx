import { Panel } from '../../shared/ui/Panel';
import { StepUpPanel } from '../stepUp/StepUpPanel';
import { useSectionLabel } from './sectionContext';

export function SecuritySection() {
  const label = useSectionLabel('Security');
  return (
    <Panel as="section" className="panel page-section settings-card" {...label}>
      <p className="muted">
        Changes to anything that runs commands need a confirmation from you. The dispatcher form
        offers the same confirmation next to its fields.
      </p>
      <StepUpPanel />
    </Panel>
  );
}
