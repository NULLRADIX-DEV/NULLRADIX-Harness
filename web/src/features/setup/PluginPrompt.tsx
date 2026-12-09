import { useQuery } from '@tanstack/react-query';
import { useId, useState } from 'react';
import { useLocation } from 'react-router';
import { ApiProblemError } from '../../shared/api/errors';
import { problemMessage } from '../../shared/api/problemMessage';
import { interfaceQuery, useUpdateInterface } from '../../shared/lib/interfaceSettings';
import {
  pluginQuery,
  type PluginInstall as PluginInstallResult,
  type PluginStatus,
} from '../../shared/query/plugin';
import { Badge, type BadgeTone } from '../../shared/ui/Badge';
import { Button } from '../../shared/ui/Button';
import { Dialog } from '../../shared/ui/Dialog';
import { FormError } from '../../shared/ui/FormError';
import { Spinner } from '../../shared/ui/Spinner';
import '../board/board.css';
import {
  Failures,
  InstallConfirmation,
  pluginActionKind,
  usePluginInstall,
} from '../settings/PluginInstall';
import { stateBadge } from '../settings/PluginSection';
import '../settings/listRows.css';
import '../settings/settings.css';
import { readPluginLater, rememberPluginLater, shouldPromptPlugin } from './pluginPromptRule';
import { useSetupSteps } from './steps';
import './setup.css';

const SAVE_FALLBACK = 'Could not save the change. Try again.';

const OUTCOMES: Readonly<
  Partial<
    Record<PluginInstallResult['accounts'][number]['outcome'], { tone: BadgeTone; text: string }>
  >
> = {
  installed: { tone: 'ok', text: 'Installed' },
  updated: { tone: 'ok', text: 'Updated' },
  'up-to-date': { tone: 'neutral', text: 'Up to date' },
};

function accountKey(account: { folder: string; name: string }): string {
  return `${account.folder}\u0000${account.name}`;
}

function AccountStates({ status }: { status: PluginStatus }) {
  return (
    <ul className="record-list" aria-label="Accounts with the plugin">
      {status.accounts.map((account) => {
        const badge = stateBadge(account);
        return (
          <li key={accountKey(account)} className="record-row">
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
      })}
    </ul>
  );
}

// What the install did; the accounts that failed show their reason in the alerts.
function Result({ done }: { done: PluginInstallResult }) {
  const worked = done.accounts.filter((account) => OUTCOMES[account.outcome] !== undefined);
  const changed = done.accounts.some(
    (account) => account.outcome === 'installed' || account.outcome === 'updated',
  );
  return (
    <div role="status" className="plugin-prompt-result">
      {worked.length > 0 && (
        <ul className="record-list" aria-label="Result per account">
          {worked.map((account) => {
            const badge = OUTCOMES[account.outcome];
            return (
              <li key={accountKey(account)} className="record-row">
                <div className="record-line">
                  <span className="record-title">{account.name}</span>
                  <span className="record-meta">
                    <code>{account.folder}</code>
                  </span>
                  <span className="record-actions">
                    {badge && <Badge tone={badge.tone}>{badge.text}</Badge>}
                  </span>
                </div>
              </li>
            );
          })}
        </ul>
      )}
      {changed && <p>Type /reload-plugins in running Claude sessions.</p>}
    </div>
  );
}

function PromptDialog({
  status,
  onNotNow,
  onClose,
}: {
  status: PluginStatus;
  onNotNow: () => void;
  onClose: () => void;
}) {
  const titleId = useId();
  const hintId = useId();
  // the title stays while the install turns every account current
  const [kind] = useState(() => pluginActionKind(status));
  const { install, confirmed, refused, confirming, error } = usePluginInstall();
  const update = useUpdateInterface();
  const [saving, setSaving] = useState(false);
  const [problem, setProblem] = useState<string | null>(null);
  const done = install.data;
  const busy = install.isPending || saving;
  // Claude Code is not there, so another try cannot work
  const missing =
    install.error instanceof ApiProblemError && install.error.code === 'claude-not-found';
  const retry = install.isError && !refused && !missing;
  const verb = kind === 'update' ? 'Update' : 'Install';

  function neverAsk() {
    setSaving(true);
    setProblem(null);
    update(
      { pluginPromptDismissed: true },
      {
        onSuccess: onClose,
        onError: (failure) => {
          setSaving(false);
          setProblem(problemMessage(failure, {}, SAVE_FALLBACK));
        },
      },
    );
  }

  function leave() {
    if (busy) return;
    if (done) onClose();
    else onNotNow();
  }

  return (
    <Dialog
      labelledBy={titleId}
      describedBy={hintId}
      className="panel db-modal form-dialog"
      onEscape={leave}
      onBackdrop={leave}
      onSubmit={(event) => {
        event.preventDefault();
        if (!done && !busy && !missing) install.mutate();
      }}
    >
      <header className="form-dialog-head">
        <h2 id={titleId}>{kind === 'update' ? 'Update' : 'Install'} the Claude plugin</h2>
        <p id={hintId} className="muted">
          NULLRADIX needs its plugin in each Claude account folder to record sessions and give
          agents its tools.
        </p>
      </header>
      {done ? <Result done={done} /> : <AccountStates status={status} />}
      {confirming && !done && (
        <InstallConfirmation confirmOnly refused={refused} confirmed={confirmed} />
      )}
      <FormError message={error ?? problem} />
      {done && <Failures done={done} />}
      <div className="actions form-dialog-actions">
        {done ? (
          <Button type="button" variant="primary" autoFocus onClick={onClose}>
            Close
          </Button>
        ) : (
          <>
            <Button type="submit" variant="primary" disabled={busy || missing}>
              {retry ? 'Try again' : verb}
            </Button>
            <Button type="button" disabled={busy} onClick={onNotNow}>
              Not now
            </Button>
            <Button type="button" disabled={busy} onClick={neverAsk}>
              Don't ask again
            </Button>
            {install.isPending && <Spinner label="Installing the plugin" />}
          </>
        )}
      </div>
    </Dialog>
  );
}

// Offers the plugin install once per tab session when an account lacks it or runs an old one.
export function PluginPrompt() {
  const settings = useQuery(interfaceQuery()).data;
  const { pathname } = useLocation();
  const [later, setLater] = useState(readPluginLater);
  // closed for this tab session, whatever the plugin state says afterwards
  const [closed, setClosed] = useState(false);
  const [open, setOpen] = useState(false);
  const watching = settings !== undefined && !settings.pluginPromptDismissed && !later && !closed;
  const plugin = useQuery({ ...pluginQuery(), enabled: watching });
  // the guide covers the plugin step first; it reads nothing once the guide is hidden
  const guide = useSetupSteps({ enabled: watching && !settings.setupDismissed });
  const pluginStep = guide.steps.find((step) => step.id === 'plugin')?.state;
  const should = shouldPromptPlugin({
    settings,
    plugin: plugin.data,
    later,
    pathname,
    pluginStep,
  });
  // once shown it stays, so an install that makes the plugin current keeps its result on screen
  if (should && !open && !closed) setOpen(true);
  if (!open || plugin.data === undefined) return null;

  return (
    <PromptDialog
      status={plugin.data}
      onNotNow={() => {
        rememberPluginLater();
        setLater(true);
        setOpen(false);
      }}
      onClose={() => {
        setClosed(true);
        setOpen(false);
      }}
    />
  );
}
