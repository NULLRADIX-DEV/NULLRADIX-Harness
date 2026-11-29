import { Panel } from '../../shared/ui/Panel';
import { StepUpPanel } from '../stepUp/StepUpPanel';

export function SecuritySection() {
  return (
    <Panel as="section" className="panel page-section" aria-labelledby="security-heading">
      <h3 id="security-heading">Confirmation</h3>
      <p className="muted">
        Changes to anything that runs commands need a confirmation from you. The dispatcher form
        offers the same confirmation next to its fields.
      </p>
      <StepUpPanel />
    </Panel>
  );
}
