import { useQuery, useQueryClient } from '@tanstack/react-query';
import { useEffect, useState } from 'react';
import { ApiProblemError } from '../../shared/api/errors';
import { problemMessage } from '../../shared/api/problemMessage';
import { Button } from '../../shared/ui/Button';
import { FormError } from '../../shared/ui/FormError';
import { Panel } from '../../shared/ui/Panel';
import { CheckSetting, NumberSetting, TextSetting } from '../dispatcher/controls';
import { STEP_UP_HOW } from '../stepUp/StepUpPanel';
import {
  backupsQuery,
  restoreDone,
  downloadBackup,
  useCreateBackup,
  useRestoreBackup,
  useSaveBackupSettings,
  type Backup,
  type Backups,
} from './queries';
import './backups.css';

const REASONS: Record<Backup['reason'], string> = {
  scheduled: 'Scheduled',
  manual: 'Manual',
  'pre-migration': 'Before an update',
  'pre-restore': 'Before a restore',
};

const SETTINGS_MESSAGES = {
  'step-up-required': `A new folder needs a confirmation. ${STEP_UP_HOW}`,
  'command-change-needs-person': 'Only the person in the app can move the backups.',
  'version-conflict': 'The settings changed meanwhile; they are loaded again, save once more.',
};

const RESTORE_MESSAGES = {
  'step-up-required': `A restore needs a confirmation. ${STEP_UP_HOW}`,
  'backup-restore-runs-active': 'Runs still write to the database. Cancel them or let them end.',
  'backup-restore-pending': 'A restore is already under way.',
};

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
  folder: string;
}

function draftOf(backups: Backups): Draft {
  return {
    enabled: backups.settings.enabled,
    intervalHours: String(backups.settings.intervalHours),
    keep: String(backups.settings.keep),
    folder: backups.settings.folder ?? '',
  };
}

function fieldError(error: unknown, field: string): string | undefined {
  if (!(error instanceof ApiProblemError)) return undefined;
  return error.fields.find((problem) => problem.field === field)?.message;
}

function SettingsForm({ backups }: { backups: Backups }) {
  const save = useSaveBackupSettings();
  const [draft, setDraft] = useState(() => draftOf(backups));
  const version = backups.settings.version ?? undefined;

  return (
    <form
      className="backup-settings"
      onSubmit={(event) => {
        event.preventDefault();
        save.mutate({
          enabled: draft.enabled,
          intervalHours: Number(draft.intervalHours),
          keep: Number(draft.keep),
          folder: draft.folder.trim() === '' ? null : draft.folder.trim(),
          ...(version === undefined ? {} : { version }),
        });
      }}
    >
      <CheckSetting
        label="Back up on a schedule"
        hint="A backup is also taken before every update changes the database."
        checked={draft.enabled}
        onChange={(enabled) => {
          setDraft({ ...draft, enabled });
        }}
      />
      <NumberSetting
        label="Hours between backups"
        value={draft.intervalHours}
        error={fieldError(save.error, 'intervalHours')}
        onChange={(intervalHours) => {
          setDraft({ ...draft, intervalHours });
        }}
      />
      <NumberSetting
        label="Backups to keep"
        hint="Older backups of any kind are removed."
        value={draft.keep}
        error={fieldError(save.error, 'keep')}
        onChange={(keep) => {
          setDraft({ ...draft, keep });
        }}
      />
      <TextSetting
        label="Folder"
        hint="Leave empty for the folder below the data folder. A new folder needs a confirmation."
        placeholder={backups.settings.folder === null ? backups.folder : ''}
        value={draft.folder}
        mono
        error={fieldError(save.error, 'folder')}
        onChange={(folder) => {
          setDraft({ ...draft, folder });
        }}
      />
      <FormError
        message={problemMessage(save.error, SETTINGS_MESSAGES, 'Could not save the settings.')}
      />
      <Button type="submit" disabled={save.isPending}>
        Save backup settings
      </Button>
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
    <div className="backup-restore" role="group" aria-label={`Restore ${backup.name}`}>
      <p>
        <strong>This replaces the whole database</strong> with the backup from{' '}
        {whenText(backup.createdAt)}. Everything changed since then is lost. Runs must have ended; a
        backup of the current database is taken first, and the dispatcher stays off afterwards.
      </p>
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
      <div className="backup-actions">
        <Button
          variant="danger"
          disabled={!matches || restore.isPending}
          onClick={() => {
            restore.mutate(
              { file: backup.name, confirm: typed.trim() },
              {
                onSuccess: onStarted,
              },
            );
          }}
        >
          Restore and restart
        </Button>
        <Button onClick={onCancel}>Cancel</Button>
      </div>
    </div>
  );
}

function LastRestoreNote({ backups }: { backups: Backups }) {
  const last = backups.lastRestore;
  if (!last) return null;
  const outcome = {
    restored: 'Restored',
    refused: 'Restore refused',
    failed: 'Restore failed',
  }[last.outcome];
  return (
    <p className={last.outcome === 'restored' ? 'muted' : 'form-error'}>
      {outcome}: {last.source} on {whenText(last.at)}. {last.detail}
      {last.safety ? ` The replaced database is kept as ${last.safety}.` : ''}
    </p>
  );
}

export function BackupsSection() {
  const queryClient = useQueryClient();
  const [restoringSince, setRestoringSince] = useState<number | null>(null);
  const backups = useQuery(backupsQuery(restoringSince));
  const create = useCreateBackup();
  const [confirming, setConfirming] = useState<string | null>(null);
  const [downloadError, setDownloadError] = useState<unknown>(null);
  const data = backups.data;

  // the restore is over once the restarted daemon reports an outcome newer than the request
  const finished = restoreDone(data, restoringSince);
  const waiting = restoringSince !== null && !finished;
  useEffect(() => {
    if (restoringSince === null || !finished) return;
    // every view read the replaced database
    void queryClient.invalidateQueries();
  }, [finished, restoringSince, queryClient]);

  const chosen = data?.items.find((backup) => backup.name === confirming);

  return (
    <Panel as="section" className="panel page-section" aria-labelledby="backups-heading">
      <h2 id="backups-heading">Backups</h2>
      {backups.isError && !waiting && <FormError message="Could not load the backups." />}
      {data && (
        <>
          <p className="field-hint muted">
            Folder: <code>{data.folder}</code>
            {data.nextDue !== null && data.nextDue !== undefined
              ? `. Next scheduled backup ${whenText(data.nextDue)}.`
              : '. The schedule is off.'}
          </p>
          {waiting ? (
            <p role="status">Restoring. The daemon stops, swaps the database and starts again.</p>
          ) : (
            <LastRestoreNote backups={data} />
          )}
          <div className="backup-actions">
            <Button
              variant="primary"
              disabled={create.isPending || waiting}
              onClick={() => {
                create.mutate();
              }}
            >
              Back up now
            </Button>
          </div>
          <FormError message={problemMessage(create.error, {}, 'Could not write the backup.')} />
          {data.items.length === 0 ? (
            <p className="muted">No backups yet.</p>
          ) : (
            <table className="backup-list">
              <thead>
                <tr>
                  <th scope="col">Taken</th>
                  <th scope="col">Why</th>
                  <th scope="col">Size</th>
                  <th scope="col">
                    <span className="visually-hidden">Actions</span>
                  </th>
                </tr>
              </thead>
              <tbody>
                {data.items.map((backup) => (
                  <tr key={backup.name}>
                    <td title={backup.name}>{whenText(backup.createdAt)}</td>
                    <td>{REASONS[backup.reason]}</td>
                    <td>{sizeText(backup.size)}</td>
                    <td className="backup-row-actions">
                      <Button
                        variant="ghost"
                        aria-label={`Download ${backup.name}`}
                        onClick={() => {
                          setDownloadError(null);
                          downloadBackup(backup.name).catch(setDownloadError);
                        }}
                      >
                        Download
                      </Button>
                      <Button
                        variant="ghost"
                        aria-label={`Restore ${backup.name}`}
                        disabled={waiting}
                        onClick={() => {
                          setConfirming(backup.name);
                        }}
                      >
                        Restore
                      </Button>
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          )}
          <FormError
            message={problemMessage(downloadError, {}, 'Could not download the backup.')}
          />
          {chosen && !waiting && (
            <RestoreConfirm
              key={chosen.name}
              backup={chosen}
              onCancel={() => {
                setConfirming(null);
              }}
              onStarted={() => {
                setConfirming(null);
                setRestoringSince(Date.now());
              }}
            />
          )}
          <SettingsForm key={data.settings.version ?? 0} backups={data} />
        </>
      )}
    </Panel>
  );
}
