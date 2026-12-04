import { useQuery, useQueryClient } from '@tanstack/react-query';
import { Alert } from '../../shared/ui/Alert';
import { EmptyState } from '../../shared/ui/EmptyState';
import { Skeleton, SkeletonGroup } from '../../shared/ui/Skeleton';
import { useEffect, useState } from 'react';
import { ApiProblemError } from '../../shared/api/errors';
import { problemMessage } from '../../shared/api/problemMessage';
import { useNow } from '../../shared/lib/useNow';
import { Button } from '../../shared/ui/Button';
import { IconButton } from '../../shared/ui/IconButton';
import { FormError } from '../../shared/ui/FormError';
import { Panel } from '../../shared/ui/Panel';
import { SettingRow } from '../settings/SettingRow';
import { useSectionLabel } from '../settings/sectionContext';
import { useUnsavedChanges } from '../settings/unsaved';
import { STEP_UP_HOW } from '../stepUp/StepUpPanel';
import { BACKUP_LABEL } from './labels';
import {
  backupsQuery,
  downloadBackup,
  restoreDone,
  useCreateBackup,
  useDeleteBackup,
  useRestoreBackup,
  useSaveBackupSettings,
  type Backup,
  type Backups,
} from './queries';
import './backups.css';
import '../settings/listRows.css';

const REASONS: Record<Backup['reason'], string> = {
  scheduled: 'Scheduled',
  manual: 'Manual',
  'pre-migration': 'Before an update',
  'pre-restore': 'Before a restore',
};

const SETTINGS_MESSAGES = {
  'step-up-required': `A new folder, fewer backups to keep or no schedule need a confirmation. ${STEP_UP_HOW}`,
  'command-change-needs-person': 'Only the person in the app can change this.',
  'version-conflict': 'The settings changed meanwhile; they are loaded again, save once more.',
};

const RESTORE_MESSAGES = {
  'step-up-required': `A restore needs a confirmation. ${STEP_UP_HOW}`,
  'backup-restore-runs-active': 'Runs still write to the database. Cancel them or let them end.',
  'backup-restore-pending': 'A restore is already under way.',
};

const DELETE_MESSAGES = {
  'step-up-required': `Deleting a backup needs a confirmation. ${STEP_UP_HOW}`,
};

// A small database is back within seconds; past this the page says why it may take longer.
const RESTORE_SLOW_MS = 3 * 60_000;

export function sizeText(bytes: number): string {
  const units = ['B', 'KB', 'MB', 'GB'];
  let value = bytes;
  let unit = 0;
  while (value >= 1024 && unit < units.length - 1) {
    value /= 1024;
    unit += 1;
  }
  return unit === 0 ? `${String(bytes)} B` : `${value.toFixed(1)} ${units[unit] ?? 'GB'}`;
}

function whenText(millis: number): string {
  return new Date(millis).toLocaleString([], { dateStyle: 'medium', timeStyle: 'short' });
}

interface Draft {
  enabled: boolean;
  intervalHours: string;
  keep: string;
  keepSafety: string;
  folder: string;
}

function draftOf(backups: Backups): Draft {
  return {
    enabled: backups.settings.enabled,
    intervalHours: String(backups.settings.intervalHours),
    keep: String(backups.settings.keep),
    keepSafety: String(backups.settings.keepSafety),
    folder: backups.settings.folder ?? '',
  };
}

function sameDraft(left: Draft, right: Draft): boolean {
  return (
    left.enabled === right.enabled &&
    left.intervalHours.trim() === right.intervalHours.trim() &&
    left.keep.trim() === right.keep.trim() &&
    left.keepSafety.trim() === right.keepSafety.trim() &&
    left.folder.trim() === right.folder.trim()
  );
}

function fieldError(error: unknown, field: string): string | undefined {
  if (!(error instanceof ApiProblemError)) return undefined;
  return error.fields.find((problem) => problem.field === field)?.message;
}

function SettingsForm({ backups }: { backups: Backups }) {
  const save = useSaveBackupSettings();
  const stored = draftOf(backups);
  const [draft, setDraft] = useState(stored);
  const version = backups.settings.version ?? undefined;
  useUnsavedChanges(!sameDraft(draft, stored));

  return (
    <form
      onSubmit={(event) => {
        event.preventDefault();
        save.mutate({
          enabled: draft.enabled,
          intervalHours: Number(draft.intervalHours),
          keep: Number(draft.keep),
          keepSafety: Number(draft.keepSafety),
          folder: draft.folder.trim() === '' ? null : draft.folder.trim(),
          ...(version === undefined ? {} : { version }),
        });
      }}
    >
      <SettingRow
        label={BACKUP_LABEL.schedule}
        hint="A backup is also taken before every update changes the database. Turning it off needs a confirmation."
        error={fieldError(save.error, 'enabled')}
      >
        {(control) => (
          <input
            {...control}
            type="checkbox"
            role="switch"
            checked={draft.enabled}
            onChange={(event) => {
              setDraft({ ...draft, enabled: event.target.checked });
            }}
          />
        )}
      </SettingRow>
      <SettingRow label={BACKUP_LABEL.interval} error={fieldError(save.error, 'intervalHours')}>
        {(control) => (
          <input
            {...control}
            className="short"
            inputMode="numeric"
            value={draft.intervalHours}
            onChange={(event) => {
              setDraft({ ...draft, intervalHours: event.target.value });
            }}
          />
        )}
      </SettingRow>
      <SettingRow
        label={BACKUP_LABEL.keep}
        hint="Older scheduled and manual backups are removed. Fewer needs a confirmation."
        error={fieldError(save.error, 'keep')}
      >
        {(control) => (
          <input
            {...control}
            className="short"
            inputMode="numeric"
            value={draft.keep}
            onChange={(event) => {
              setDraft({ ...draft, keep: event.target.value });
            }}
          />
        )}
      </SettingRow>
      <SettingRow
        label={BACKUP_LABEL.keepSafety}
        hint="Backups taken before an update or a restore, counted apart: other backups never remove them. Fewer needs a confirmation."
        error={fieldError(save.error, 'keepSafety')}
      >
        {(control) => (
          <input
            {...control}
            className="short"
            inputMode="numeric"
            value={draft.keepSafety}
            onChange={(event) => {
              setDraft({ ...draft, keepSafety: event.target.value });
            }}
          />
        )}
      </SettingRow>
      <SettingRow
        label={BACKUP_LABEL.folder}
        hint="Empty for the folder below the data folder. A new folder needs a confirmation; backups in the old one stay there."
        error={fieldError(save.error, 'folder')}
        wide
      >
        {(control) => (
          <input
            {...control}
            className="mono"
            placeholder={backups.settings.folder === null ? backups.folder : ''}
            value={draft.folder}
            autoComplete="off"
            spellCheck={false}
            onChange={(event) => {
              setDraft({ ...draft, folder: event.target.value });
            }}
          />
        )}
      </SettingRow>
      <FormError
        message={problemMessage(save.error, SETTINGS_MESSAGES, 'Could not save the settings.')}
      />
      <div className="form-row">
        <Button type="submit" disabled={save.isPending}>
          Save backup settings
        </Button>
      </div>
    </form>
  );
}

function RestoreConfirm({
  backup,
  onCancel,
  onStarted,
}: {
  backup: Backup;
  onCancel: () => void;
  onStarted: () => void;
}) {
  const restore = useRestoreBackup();
  const [typed, setTyped] = useState('');
  const matches = typed.trim() === backup.name;
  return (
    <div className="backup-confirm" role="group" aria-label={`Restore ${backup.name}`}>
      <p>
        <strong>This replaces the whole database</strong> with the backup from{' '}
        {whenText(backup.createdAt)}: boards, tickets, settings and browser sessions go back to that
        moment, and what changed since then is gone. Runs must have ended. A backup of the current
        database is taken first, and the dispatcher stays off afterwards.
      </p>
      <p className="muted">{KEY_NOT_IN_BACKUPS}</p>
      <label className="field">
        <span>
          Type <code>{backup.name}</code> to confirm
        </span>
        <input
          className="mono"
          value={typed}
          autoComplete="off"
          spellCheck={false}
          onChange={(event) => {
            setTyped(event.target.value);
          }}
        />
      </label>
      <FormError
        message={problemMessage(restore.error, RESTORE_MESSAGES, 'Could not start the restore.')}
      />
      <div className="form-row">
        <Button
          variant="danger"
          disabled={!matches || restore.isPending}
          onClick={() => {
            restore.mutate({ file: backup.name, confirm: typed.trim() }, { onSuccess: onStarted });
          }}
        >
          Restore and restart
        </Button>
        <Button onClick={onCancel}>Cancel</Button>
      </div>
    </div>
  );
}

function DeleteConfirm({ backup, onDone }: { backup: Backup; onDone: () => void }) {
  const remove = useDeleteBackup();
  return (
    <div className="backup-confirm" role="group" aria-label={`Delete ${backup.name}`}>
      <p>
        Delete the backup from <strong>{whenText(backup.createdAt)}</strong>? This cannot be undone.
      </p>
      <FormError message={problemMessage(remove.error, DELETE_MESSAGES, 'Could not delete it.')} />
      <div className="form-row">
        <Button
          variant="danger"
          disabled={remove.isPending}
          onClick={() => {
            remove.mutate(backup.name, { onSuccess: onDone });
          }}
        >
          Delete backup
        </Button>
        <Button onClick={onDone}>Cancel</Button>
      </div>
    </div>
  );
}

export const KEY_NOT_IN_BACKUPS =
  'Stored tokens come back encrypted, but the data key is not part of a backup. On another machine or profile, and for a backup from before tokens moved into the database, enter the tokens again.';

export const KEY_MISSING_AFTER_RESTORE =
  'This machine does not hold the data key of the restored database, so its stored tokens cannot be read. Reset the secrets in Settings > Accounts, then enter the tokens again.';

function LastRestoreNote({ backups }: { backups: Backups }) {
  const last = backups.lastRestore;
  if (!last) return null;
  const outcome = {
    restored: `Restored ${last.source}`,
    refused: `${last.source} was not restored`,
    failed: `Restoring ${last.source} failed`,
  }[last.outcome];
  return (
    <p className={last.outcome === 'restored' ? 'muted' : 'form-error'}>
      {outcome} on {whenText(last.at)}: {last.detail}
      {last.safety ? `. The replaced database is kept as the backup ${last.safety}.` : ''}
      {last.vaultKeyPresent === false && <> {KEY_MISSING_AFTER_RESTORE}</>}
    </p>
  );
}

type Asking = { kind: 'restore' | 'delete'; name: string } | null;

export function BackupsSection() {
  const queryClient = useQueryClient();
  const [restoringSince, setRestoringSince] = useState<number | null>(null);
  const backups = useQuery(backupsQuery(restoringSince));
  const create = useCreateBackup();
  const [asking, setAsking] = useState<Asking>(null);
  const [downloadError, setDownloadError] = useState<unknown>(null);
  const label = useSectionLabel('Backups');
  const now = useNow(restoringSince !== null);
  const data = backups.data;

  const finished = restoreDone(data, restoringSince);
  const waiting = restoringSince !== null && !finished;
  const waited = restoringSince === null ? 0 : Math.max(0, now - restoringSince);
  useEffect(() => {
    if (restoringSince === null || !finished) return;
    // every view read the replaced database
    void queryClient.invalidateQueries();
  }, [finished, restoringSince, queryClient]);

  const chosen = data?.items.find((backup) => backup.name === asking?.name);

  return (
    <Panel as="section" className="panel page-section settings-card" {...label}>
      {backups.isPending && (
        <SkeletonGroup label="backups" className="skeleton-stack">
          <Skeleton variant="block" height="56px" />
          <Skeleton variant="block" height="56px" />
        </SkeletonGroup>
      )}
      {backups.isError && !waiting && (
        <Alert
          tone="danger"
          title="Could not load the backups."
          onRetry={() => {
            void backups.refetch();
          }}
        />
      )}
      {data && (
        <>
          <p className="setting-hint">
            Folder: <code>{data.folder}</code>
            {data.nextDue !== null && data.nextDue !== undefined
              ? `. Next scheduled backup ${whenText(data.nextDue)}.`
              : '. The schedule is off.'}
          </p>
          {data.folderProblem && (
            <FormError message={`The folder is not used: ${data.folderProblem}`} />
          )}
          {data.lastFailure && (
            <FormError
              message={`The scheduled backup of ${whenText(data.lastFailure.at)} failed: ${data.lastFailure.detail}`}
            />
          )}
          {waiting ? (
            <div role="status">
              <p>
                Restoring for {Math.round(waited / 1000)} s. The daemon stops, swaps the database
                and starts again.
              </p>
              {waited > RESTORE_SLOW_MS && (
                <p className="muted">
                  A large database takes a while to copy and migrate. If NULLRADIX was closed, start
                  it again; nullradix backup list shows what happened.
                </p>
              )}
            </div>
          ) : (
            <LastRestoreNote backups={data} />
          )}
          <div className="form-row">
            <Button
              variant="primary"
              disabled={create.isPending || waiting}
              onClick={() => {
                create.mutate();
              }}
            >
              {BACKUP_LABEL.now}
            </Button>
          </div>
          <FormError message={problemMessage(create.error, {}, 'Could not write the backup.')} />
          {data.items.length === 0 ? (
            !data.folderProblem && (
              <EmptyState
                title="No backups yet."
                hint="Make the first one with the button above."
              />
            )
          ) : (
            <div className="backup-list-wrap">
              <table className="backup-list">
                <thead>
                  <tr>
                    <th scope="col">Backup</th>
                    <th scope="col">
                      <span className="visually-hidden">Actions</span>
                    </th>
                  </tr>
                </thead>
                <tbody>
                  {data.items.map((backup) => (
                    <tr className="record-row" key={backup.name}>
                      <td>
                        <span className="record-title" title={backup.name}>
                          {whenText(backup.createdAt)}
                        </span>
                        <span className="record-meta">
                          <span>{REASONS[backup.reason]}</span>
                          <span>{sizeText(backup.size)}</span>
                        </span>
                      </td>
                      <td className="backup-row-actions">
                        <div className="record-actions">
                          <IconButton
                            icon="download"
                            variant="ghost"
                            label={`${BACKUP_LABEL.download} ${backup.name}`}
                            onClick={() => {
                              setDownloadError(null);
                              downloadBackup(backup.name).catch(setDownloadError);
                            }}
                          />
                          <Button
                            variant="ghost"
                            className="small"
                            aria-label={`${BACKUP_LABEL.restore} ${backup.name}`}
                            disabled={waiting}
                            onClick={() => {
                              setAsking({ kind: 'restore', name: backup.name });
                            }}
                          >
                            {BACKUP_LABEL.restore}
                          </Button>
                          <IconButton
                            icon="remove"
                            variant="ghost"
                            label={`${BACKUP_LABEL.remove} ${backup.name}`}
                            disabled={waiting}
                            onClick={() => {
                              setAsking({ kind: 'delete', name: backup.name });
                            }}
                          />
                        </div>
                      </td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          )}
          <FormError
            message={problemMessage(downloadError, {}, 'Could not download the backup.')}
          />
          {chosen && !waiting && asking?.kind === 'restore' && (
            <RestoreConfirm
              key={chosen.name}
              backup={chosen}
              onCancel={() => {
                setAsking(null);
              }}
              onStarted={() => {
                setAsking(null);
                setRestoringSince(Date.now());
              }}
            />
          )}
          {chosen && !waiting && asking?.kind === 'delete' && (
            <DeleteConfirm
              key={chosen.name}
              backup={chosen}
              onDone={() => {
                setAsking(null);
              }}
            />
          )}
          <SettingsForm key={data.settings.version ?? 0} backups={data} />
        </>
      )}
    </Panel>
  );
}
