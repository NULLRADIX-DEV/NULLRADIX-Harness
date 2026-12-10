import { useQuery } from '@tanstack/react-query';
import { pluginQuery, type PluginAccount } from '../../shared/query/plugin';
import { Alert } from '../../shared/ui/Alert';
import { Badge, type BadgeTone } from '../../shared/ui/Badge';
import { EmptyState } from '../../shared/ui/EmptyState';
import { Panel } from '../../shared/ui/Panel';
import { Skeleton, SkeletonGroup } from '../../shared/ui/Skeleton';
import { PLUGIN_LABEL } from './labels';
import { PluginInstall } from './PluginInstall';
import { useSectionLabel } from './sectionContext';
import './listRows.css';

export function stateBadge(account: PluginAccount): { tone: BadgeTone; text: string } {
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

export function PluginSection() {
  const status = useQuery(pluginQuery());
  const label = useSectionLabel('Claude plugin');
  const data = status.data;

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
      {data && (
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
          <PluginInstall status={data} />
        </>
      )}
    </Panel>
  );
}
