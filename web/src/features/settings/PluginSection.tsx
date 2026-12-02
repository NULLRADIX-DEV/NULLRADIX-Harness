import { useQuery } from '@tanstack/react-query';
import { ApiProblemError } from '../../shared/api/errors';
import { problemMessage } from '../../shared/api/problemMessage';
import {
  pluginQuery,
  useInstallPlugin,
  type PluginAccount,
  type PluginInstall,
  type PluginStatus,
} from '../../shared/query/plugin';
import { Alert } from '../../shared/ui/Alert';
import { Badge, type BadgeTone } from '../../shared/ui/Badge';
import { Button } from '../../shared/ui/Button';
import { EmptyState } from '../../shared/ui/EmptyState';
import { FormError } from '../../shared/ui/FormError';
import { Panel } from '../../shared/ui/Panel';
import { Skeleton, SkeletonGroup } from '../../shared/ui/Skeleton';
import { Spinner } from '../../shared/ui/Spinner';
import { useToast } from '../../shared/ui/Toast';
import { useNow } from '../../shared/lib/useNow';
import { sessionQuery } from '../session/queries';
import { StepUpPanel } from '../stepUp/StepUpPanel';
import { stepUpSettingQuery } from '../stepUp/queries';
import { PLUGIN_LABEL } from './labels';
import { useSectionLabel } from './sectionContext';
import './listRows.css';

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

function stateBadge(account: PluginAccount): { tone: BadgeTone; text: string } {
  const version = account.installedVersion ?? '';
  switch (account.state) {
    case 'current':
      return { tone: 'ok', text: `Installed ${version}`.trim() };
    case 'outdated':
      return { tone: 'waiting', text: `Outdated ${version}`.trim() };
    case 'not-installed':
      return { tone: 'neutral', text: 'Not installed' };
    case 'failed':
      return { tone: 'danger', text: 'Folder not usable' };
  }
}

function plural(count: number, noun: string): string {
  return `${String(count)} ${noun}${count === 1 ? '' : 's'}`;
}

// The toast text of an install; null when every account failed, as the alerts say it.
export function resultMessage(done: PluginInstall): string | null {
  const changed = done.accounts.filter(
    (account) => account.outcome === 'installed' || account.outcome === 'updated',
  ).length;
  const current = done.accounts.filter((account) => account.outcome === 'up-to-date').length;
  if (changed > 0) return `Plugin installed in ${plural(changed, 'account')}.`;
  if (current > 0) return 'The plugin is up to date everywhere.';
  return null;
}

function askedForConfirmation(error: unknown): boolean {
  return error instanceof ApiProblemError && error.code === 'step-up-required';
}

function installError(error: unknown): string | null {
  // the confirmation panel says it
  if (askedForConfirmation(error)) return null;
  if (error instanceof ApiProblemError && error.code === 'plugin-install-failed') {
    return error.detail;
  }
  return problemMessage(error, MESSAGES, 'Could not install the plugin.');
}

function AccountRow({ account }: { account: PluginAccount }) {
  const badge = stateBadge(account);
  return (
    <li className="record-row">
      <div className="record-line">
        <span className="record-title">{account.name}</span>
        <span className="record-meta">
          <code>{account.folder}</code>
          {account.problem && <span>{account.problem}</span>}
        </span>
        <span className="record-actions">
          <Badge tone={badge.tone}>{badge.text}</Badge>
        </span>
      </div>
    </li>
  );
}

function Failures({ done }: { done: PluginInstall }) {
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

export function PluginSection() {
  const status = useQuery(pluginQuery());
  const install = useInstallPlugin();
  const toast = useToast();
  const label = useSectionLabel('Claude plugin');
  const data = status.data;
  const action = data ? pluginAction(data) : null;
  const session = useQuery(sessionQuery());
  const setting = useQuery(stepUpSettingQuery());
  const until = session.data?.elevatedUntil ?? null;
  const now = useNow(until !== null);
  const confirmed = until !== null && until > now;
  const refused = askedForConfirmation(install.error);
  // an install needs a confirmed session while the check is on
  const needsConfirmation =
    (setting.data?.required ?? true) && session.data !== undefined && !confirmed;

  return (
    <Panel as="section" className="panel page-section settings-card" {...label}>
      {status.isPending && (
        <SkeletonGroup label="plugin" className="skeleton-stack">
          <Skeleton variant="block" height="56px" />
        </SkeletonGroup>
      )}
      {status.isError && (
        <Alert
          tone="danger"
          title="Could not read the plugin state."
          onRetry={() => {
            void status.refetch();
          }}
        />
      )}
      {data && action && (
        <>
          <p className="setting-hint">
            The plugin gives Claude Code the NULLRADIX tools and hooks. It goes into the Claude
            folder of every account and is switched on per project. This is NULLRADIX{' '}
            {data.daemonVersion}.
          </p>
          {data.accounts.length === 0 ? (
            <EmptyState
              title="No Claude folder found."
              hint="Add an account or start Claude Code once."
            />
          ) : (
            <div role="group" aria-label={PLUGIN_LABEL.accounts}>
              <ul className="record-list">
                {data.accounts.map((account) => (
                  <AccountRow key={`${account.folder}\u0000${account.name}`} account={account} />
                ))}
              </ul>
            </div>
          )}
          {(needsConfirmation || refused) && (
            <>
              <p className="setting-hint">
                Installing writes into the Claude folders and needs a confirmed session.
              </p>
              <StepUpPanel />
            </>
          )}
          {refused && confirmed && <p role="status">Confirmed - install now.</p>}
          <div className="form-row">
            <Button
              variant={action.primary ? 'primary' : 'secondary'}
              disabled={install.isPending}
              onClick={() => {
                install.mutate(undefined, {
                  onSuccess: (done) => {
                    const message = resultMessage(done);
                    if (message) toast({ message, tone: 'success' });
                  },
                });
              }}
            >
              {action.label}
            </Button>
            {install.isPending && <Spinner label="Installing the plugin" />}
          </div>
          <FormError message={installError(install.error)} />
          {install.data && <Failures done={install.data} />}
        </>
      )}
    </Panel>
  );
}
