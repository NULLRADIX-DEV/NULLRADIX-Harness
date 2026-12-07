import { useState } from 'react';
import { accountKeys } from '../accounts/queries';
import { Alert } from '../../shared/ui/Alert';
import { FormError } from '../../shared/ui/FormError';
import { Panel } from '../../shared/ui/Panel';
import { Switch } from '../../shared/ui/Switch';
import { useInvalidate } from '../../shared/query/useInvalidate';
import { useInterfaceControls } from './interfaceControls';
import { USAGE_LABEL } from './labels';
import { SettingRow } from './SettingRow';
import { useSectionLabel } from './sectionContext';

export function usageHint(on: boolean): string {
  return on
    ? 'On: the daemon reads the Claude login of your accounts and asks Anthropic for the limits.'
    : 'Off: the daemon reads no Claude login and asks Anthropic nothing.';
}

// The warning stands open before the switch, so nobody agrees without reading it.
function Warning() {
  return (
    <Alert tone="warning" title="Read this before you turn it on">
      <p>
        To read the limits, the daemon sends the sign-in token of your Claude login to an
        undocumented Anthropic endpoint. Anthropic may treat this as not permitted. With a company
        account, clear it with IT or legal first.
      </p>
      <ul>
        <li>If the endpoint changes or is blocked, the limits disappear.</li>
        <li>Anthropic provides this sign-in only for Claude Code and its own apps.</li>
        <li>The token is read from the Claude login file and sent only to Anthropic.</li>
      </ul>
    </Alert>
  );
}

export function UsageSection() {
  const { settings, ready, loadFailed, save, errorOf } = useInterfaceControls();
  const [understood, setUnderstood] = useState(false);
  const invalidateAccounts = useInvalidate(accountKeys.all);
  const label = useSectionLabel('Usage');
  const on = settings.claudeUsage;
  return (
    <Panel as="section" className="panel page-section settings-card" {...label}>
      {loadFailed && <FormError message="Could not load the usage setting." />}
      {!on && (
        <div className="usage-warning">
          <Warning />
          <label className="check">
            <input
              type="checkbox"
              disabled={!ready}
              checked={understood}
              onChange={(event) => {
                setUnderstood(event.target.checked);
              }}
            />
            {USAGE_LABEL.understood}
          </label>
        </div>
      )}
      <SettingRow label={USAGE_LABEL.switch} hint={usageHint(on)} error={errorOf('claudeUsage')}>
        {(control) => (
          <Switch
            {...control}
            disabled={!ready || (!on && !understood)}
            checked={on}
            onChange={(claudeUsage) => {
              setUnderstood(false);
              save({ claudeUsage }, () => {
                void invalidateAccounts();
              });
            }}
          />
        )}
      </SettingRow>
    </Panel>
  );
}
