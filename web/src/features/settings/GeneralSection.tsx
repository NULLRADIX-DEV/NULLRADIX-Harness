import { useNavigate } from 'react-router';
import { Button } from '../../shared/ui/Button';
import { Panel } from '../../shared/ui/Panel';
import { AutostartRow } from './AutostartSection';
import { useInterfaceControls } from './interfaceControls';
import { GENERAL_LABEL } from './labels';
import { SettingRow } from './SettingRow';
import { useSectionLabel } from './sectionContext';

// Brings the guide back into the sidebar and opens it.
function GuideRow() {
  const { ready, save, errorOf } = useInterfaceControls();
  const navigate = useNavigate();
  return (
    <SettingRow
      label={GENERAL_LABEL.guide}
      hint="The first steps to set up NULLRADIX, with an entry in the sidebar."
      error={errorOf('setupDismissed')}
    >
      {(control) => (
        <Button
          {...(control['aria-describedby'] && { 'aria-describedby': control['aria-describedby'] })}
          disabled={!ready}
          onClick={() => {
            save({ setupDismissed: false }, () => {
              void navigate('/setup');
            });
          }}
        >
          {GENERAL_LABEL.showGuide}
        </Button>
      )}
    </SettingRow>
  );
}

export function GeneralSection() {
  const label = useSectionLabel('General');
  return (
    <Panel as="section" className="panel page-section settings-card" {...label}>
      <AutostartRow />
      <GuideRow />
    </Panel>
  );
}
