import { useId, useState } from 'react';
import { FormError } from '../../shared/ui/FormError';
import { Panel } from '../../shared/ui/Panel';
import { Switch } from '../../shared/ui/Switch';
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
function Warning({ id }: { id: string }) {
  return (
    <div id={id} className="alert alert-warning" role="note">
      <div className="alert-body">
        <p className="alert-title">Read this before you turn it on</p>
        <div className="alert-text">
          <p>
            To read the limits, the daemon takes the sign-in token from the{' '}
            <code>.credentials.json</code> file of each Claude login and calls the undocumented
            Anthropic endpoint <code>api.anthropic.com/api/oauth/usage</code> with it. Anthropic may
            treat this as not permitted. With a company account, clear it with IT or legal first.
          </p>
          <ul>
            <li>If the endpoint changes or is blocked, the limits disappear.</li>
            <li>
              Anthropic provides this sign-in only for Claude Code and its own apps and may act
              without notice.
            </li>
            <li>
              The token is sent only to Anthropic and kept nowhere else. The daemon asks at most
              once a minute per account and may renew an expired login in its file, as Claude Code
              does.
            </li>
          </ul>
        </div>
      </div>
    </div>
  );
}

export function UsageSection() {
  const { settings, ready, loadFailed, save, errorOf } = useInterfaceControls();
  const [understood, setUnderstood] = useState(false);
  const label = useSectionLabel('Usage');
  const warningId = useId();
  const on = settings.claudeUsage;
  return (
    <Panel as="section" className="panel page-section settings-card" {...label}>
      {loadFailed && <FormError message="Could not load the usage setting." />}
      {!on && (
        <div className="usage-warning">
          <Warning id={warningId} />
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
            aria-describedby={
              [control['aria-describedby'], on ? undefined : warningId].filter(Boolean).join(' ') ||
              undefined
            }
            disabled={!ready || (!on && !understood)}
            checked={on}
            onChange={(claudeUsage) => {
              setUnderstood(false);
              save({ claudeUsage });
            }}
          />
        )}
      </SettingRow>
    </Panel>
  );
}
