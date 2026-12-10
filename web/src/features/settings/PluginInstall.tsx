import { ApiProblemError } from '../../shared/api/errors';
import { problemFix } from '../../shared/api/problemFixes';
import { problemMessage } from '../../shared/api/problemMessage';
import {
  useInstallPlugin,
  type PluginInstall as PluginInstallResult,
  type PluginStatus,
} from '../../shared/query/plugin';
import { Alert } from '../../shared/ui/Alert';
import { Button } from '../../shared/ui/Button';
import { FormError } from '../../shared/ui/FormError';
import { Spinner } from '../../shared/ui/Spinner';
import { useToast } from '../../shared/ui/Toast';
import { StepUpConfirm, StepUpPanel } from '../stepUp/StepUpPanel';
import { askedForConfirmation, useConfirmation } from '../stepUp/useConfirmation';
import { PLUGIN_LABEL } from './labels';

const MESSAGES = {
  'claude-not-found': 'Claude Code was not found. Install it, then try again.',
  'claude-failed': 'Claude Code did not answer. The daemon log says why.',
  'command-change-needs-person': 'Only the person in the app can install the plugin.',
  'decision-needs-person': 'Only the person in the app can install the plugin.',
  'plugin-install-running': 'An install is already running. Wait for it to end.',
};

interface Action {
  label: string;
  primary: boolean;
}

// What the button does: install where it is missing, update where it lags, else repair.
export function pluginAction(status: PluginStatus): Action {
  const states = status.accounts.map((account) => account.state);
  if (states.length === 0 || states.includes('not-installed')) {
    return { label: PLUGIN_LABEL.install, primary: true };
  }
  if (states.includes('outdated')) return { label: PLUGIN_LABEL.update, primary: true };
  return { label: PLUGIN_LABEL.repair, primary: false };
}

function plural(count: number, noun: string): string {
  return `${String(count)} ${noun}${count === 1 ? '' : 's'}`;
}

// The toast text of an install; null when every account failed, as the alerts say it.
export function resultMessage(done: PluginInstallResult): string | null {
  const changed = done.accounts.filter(
    (account) => account.outcome === 'installed' || account.outcome === 'updated',
  ).length;
  const current = done.accounts.filter((account) => account.outcome === 'up-to-date').length;
  if (changed > 0) return `Plugin installed in ${plural(changed, 'account')}.`;
  if (current > 0) return 'The plugin is up to date everywhere.';
  return null;
}

function installError(error: unknown): string | null {
  // the confirmation panel says it
  if (askedForConfirmation(error)) return null;
  if (error instanceof ApiProblemError && error.code === 'plugin-install-failed') {
    return error.detail;
  }
  return problemMessage(error, MESSAGES, 'Could not install the plugin.');
}

function Failures({ done }: { done: PluginInstallResult }) {
  const failed = done.accounts.filter((account) => account.outcome === 'failed');
  return (
    <>
      {done.accounts.length === 0 && (
        <Alert tone="warning" title="Nothing was installed.">
          No account has a usable Claude folder. Add an account or start Claude Code once.
        </Alert>
      )}
      {failed.map((account) => (
        <Alert
          key={`${account.folder}\u0000${account.name}`}
          tone="danger"
          title={`${account.name}: the plugin was not installed.`}
        >
          {account.problem}
        </Alert>
      ))}
    </>
  );
}

// The install button with its confirmation; the guide shows no switch of the check.
export function PluginInstall({
  status,
  confirmOnly = false,
}: {
  status: PluginStatus;
  confirmOnly?: boolean;
}) {
  const toast = useToast();
  // the toast belongs to the install, so it shows even when the page has moved on by then
  const install = useInstallPlugin((done) => {
    const message = resultMessage(done);
    if (message) toast({ message, tone: 'success' });
  });
  const action = pluginAction(status);
  // an install needs a confirmed session while the check is on
  const { confirmed, needsConfirmation } = useConfirmation();
  const refused = askedForConfirmation(install.error);
  return (
    <>
      {(needsConfirmation || refused) && (
        <>
          <p className="setting-hint">
            Installing writes into the Claude folders and needs a confirmed session.
          </p>
          {confirmOnly ? <StepUpConfirm /> : <StepUpPanel />}
        </>
      )}
      {refused && confirmed && <p role="status">Confirmed - install now.</p>}
      <div className="form-row">
        <Button
          variant={action.primary ? 'primary' : 'secondary'}
          disabled={install.isPending}
          onClick={() => {
            install.mutate();
          }}
        >
          {action.label}
        </Button>
        {install.isPending && <Spinner label="Installing the plugin" />}
      </div>
      <FormError message={installError(install.error)} fix={problemFix(install.error)} />
      {install.data && <Failures done={install.data} />}
    </>
  );
}
