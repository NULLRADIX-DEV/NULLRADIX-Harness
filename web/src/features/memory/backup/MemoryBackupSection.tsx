import { useQuery } from '@tanstack/react-query';
import { useState } from 'react';
import { ApiProblemError } from '../../../shared/api/errors';
import { problemMessage } from '../../../shared/api/problemMessage';
import { Alert } from '../../../shared/ui/Alert';
import { Badge } from '../../../shared/ui/Badge';
import { Button } from '../../../shared/ui/Button';
import { FormError } from '../../../shared/ui/FormError';
import { Panel } from '../../../shared/ui/Panel';
import { Skeleton, SkeletonGroup } from '../../../shared/ui/Skeleton';
import { Switch } from '../../../shared/ui/Switch';
import { SettingRow } from '../../settings/SettingRow';
import { STEP_UP_HOW, StepUpConfirm } from '../../stepUp/StepUpPanel';
import { askedForConfirmation } from '../../stepUp/useConfirmation';
import { useSectionLabel } from '../../settings/sectionContext';
import { useUnsavedChanges } from '../../settings/unsaved';
import { MEMORY_BACKUP_LABEL } from './labels';
import {
  memoryBackupBranchesQuery,
  memoryBackupQuery,
  useImportMemoryBackup,
  useRunMemoryBackup,
  useSaveMemoryBackup,
  type MemoryBackup,
  type MemoryBackupBranches,
  type MemoryBackupSettings,
  type MemoryBackupStatus,
} from './queries';
import './memoryBackup.css';

const MESSAGES = {
  'decision-needs-person': 'Only a person changes the backup.',
  'command-change-needs-person': 'Only the person in the app can change this.',
  'step-up-required': `A new folder, push turned on or a new remote need a confirmation. ${STEP_UP_HOW}`,
  'memory-backup-running': 'A backup or import is running right now. Try again in a moment.',
  'memory-backup-invalid': 'The settings do not fit.',
  'memory-backup-import-first':
    'The branch of this computer on the remote has entries this memory does not know. Import it first, or back up anyway.',
  'memory-backup-push-failed': 'The commit is made, but the push failed.',
  'memory-backup-push-rejected':
    'The branch of this computer on the remote moved on elsewhere. Was this computer restored or copied? Only if its older backup is not needed, remove that branch on the remote.',
};

function whenText(millis: number): string {
  return new Date(millis).toLocaleString([], { dateStyle: 'medium', timeStyle: 'short' });
}

function fieldError(error: unknown, field: string): string | undefined {
  if (!(error instanceof ApiProblemError)) return undefined;
  return error.fields.find((problem) => problem.field === field)?.message;
}

function sameSettings(left: MemoryBackupSettings, right: MemoryBackupSettings): boolean {
  return (
    (left.path ?? '').trim() === (right.path ?? '').trim() &&
    left.enabled === right.enabled &&
    left.push === right.push &&
    left.remote.trim() === right.remote.trim()
  );
}

export function statusText(status: MemoryBackupStatus): string {
  if (status.running) return 'Backing up now';
  if (status.pending) return 'A change waits for its backup';
  if (status.lastRunAt === null || status.lastRunAt === undefined) return 'No backup yet';
  return status.lastError ? 'The last backup failed' : 'Up to date';
}

function Status({ status }: { status: MemoryBackupStatus }) {
  const tone = status.lastError ? 'danger' : status.pending || status.running ? 'waiting' : 'ok';
  const commit = status.lastCommit ?? null;
  return (
    <div className="memory-backup-status">
      <Badge tone={tone} role="status">
        {statusText(status)}
      </Badge>
      <dl className="memory-backup-facts">
        <div>
          <dt>Last backup</dt>
          <dd>
            {status.lastRunAt === null || status.lastRunAt === undefined
              ? 'never'
              : whenText(status.lastRunAt)}
          </dd>
        </div>
        <div>
          <dt>Last commit</dt>
          <dd>
            {commit === null ? 'none' : <code title={commit}>{commit.slice(0, 10)}</code>}
            {status.lastCommitAt !== null && status.lastCommitAt !== undefined
              ? `, ${whenText(status.lastCommitAt)}`
              : ''}
          </dd>
        </div>
        <div>
          <dt>Entries</dt>
          <dd>
            {String(status.entries)}
            {status.skippedSecrets > 0
              ? `, ${String(status.skippedSecrets)} left out for secrets`
              : ''}
          </dd>
        </div>
        {status.lastPushAt !== null && status.lastPushAt !== undefined && (
          <div>
            <dt>Last push</dt>
            <dd>{whenText(status.lastPushAt)}</dd>
          </div>
        )}
      </dl>
      {status.lastError && <p className="form-error memory-backup-error">{status.lastError}</p>}
      {status.warning && <p className="muted">{status.warning}</p>}
    </div>
  );
}

// The branch to import: the one picked, else the newest of another computer.
function chosenBranch(branches: MemoryBackupBranches | undefined, picked: string | null) {
  if (branches === undefined) return null;
  if (picked !== null && branches.items.some((item) => item.name === picked)) return picked;
  return branches.items.find((item) => !item.own)?.name ?? null;
}

function BranchChoice({
  branches,
  pending,
  failed,
  chosen,
  onChoose,
}: {
  branches: MemoryBackupBranches | undefined;
  pending: boolean;
  failed: boolean;
  chosen: string | null;
  onChoose: (name: string) => void;
}) {
  if (pending) return <p className="muted">Fetching the branches from the remote.</p>;
  if (failed || branches === undefined) {
    return <p className="form-error">Could not list the branches.</p>;
  }
  if (branches.items.length === 0) {
    return <p className="muted">No computer has a backup branch in this folder yet.</p>;
  }
  const picked = chosenBranch(branches, chosen);
  return (
    <fieldset className="memory-backup-branches">
      <legend className="muted">Backup branches</legend>
      {branches.items.map((item) => (
        <label key={item.name}>
          <input
            type="radio"
            name="memory-backup-branch"
            checked={picked === item.name}
            onChange={() => {
              onChoose(item.name);
            }}
          />
          <span className="mono">{item.name}</span>
          <span className="muted">
            {item.own ? 'this computer, ' : ''}
            {`${String(item.entries)} ${item.entries === 1 ? 'entry' : 'entries'}, ${whenText(item.lastCommitAt)}`}
          </span>
        </label>
      ))}
    </fieldset>
  );
}

function Form({ backup }: { backup: MemoryBackup }) {
  const save = useSaveMemoryBackup();
  const run = useRunMemoryBackup();
  const restore = useImportMemoryBackup();
  const stored = backup.settings;
  const [draft, setDraft] = useState(stored);
  const [asking, setAsking] = useState(false);
  const [forcing, setForcing] = useState(false);
  const [chosen, setChosen] = useState<string | null>(null);
  const branches = useQuery(memoryBackupBranchesQuery(asking));
  const dirty = !sameSettings(draft, stored);
  useUnsavedChanges(dirty);
  const path = draft.path ?? '';
  const busy = save.isPending || run.isPending || restore.isPending;
  return (
    <>
      <form
        onSubmit={(event) => {
          event.preventDefault();
          save.mutate(
            {
              ...draft,
              path: path.trim() === '' ? null : path.trim(),
              remote: draft.remote.trim(),
            },
            {
              onSuccess: (saved) => {
                setDraft(saved.settings);
              },
            },
          );
        }}
      >
        <SettingRow
          wide
          label={MEMORY_BACKUP_LABEL.folder}
          hint="A git work tree, or an empty or new folder that NULLRADIX turns into one. Commits go to the branch of this computer, nullradix-memory/<computer>, one file per entry; your branches, index and working tree are not touched."
          error={fieldError(save.error, 'path')}
        >
          {(control) => (
            <input
              {...control}
              className="mono"
              value={path}
              placeholder="C:\Users\you\memory-backup"
              onChange={(event) => {
                setDraft({ ...draft, path: event.target.value });
              }}
            />
          )}
        </SettingRow>
        <SettingRow
          label={MEMORY_BACKUP_LABEL.enabled}
          hint="After memory changes, 30 seconds after the last one and at most once a minute, the entries are written and committed. Entries with secrets, skills and scripts are left out."
        >
          {(control) => (
            <Switch
              {...control}
              checked={draft.enabled}
              onChange={(enabled) => {
                setDraft({ ...draft, enabled });
              }}
            />
          )}
        </SettingRow>
        <SettingRow
          label={MEMORY_BACKUP_LABEL.push}
          hint="Off: nothing leaves this computer. On: only the branch of this computer is pushed to the remote, no hooks run. The branch name contains the name of this computer, which the remote sees."
        >
          {(control) => (
            <Switch
              {...control}
              checked={draft.push}
              onChange={(push) => {
                setDraft({ ...draft, push });
              }}
            />
          )}
        </SettingRow>
        <SettingRow
          label={MEMORY_BACKUP_LABEL.remote}
          hint="Name of the git remote of that folder."
          error={fieldError(save.error, 'remote')}
        >
          {(control) => (
            <input
              {...control}
              value={draft.remote}
              onChange={(event) => {
                setDraft({ ...draft, remote: event.target.value });
              }}
            />
          )}
        </SettingRow>
        <div className="form-row">
          <Button type="submit" variant="primary" disabled={!dirty || busy}>
            Save
          </Button>
          <Button
            type="button"
            disabled={busy || dirty || stored.path === null}
            onClick={() => {
              run.mutate(false);
            }}
          >
            {MEMORY_BACKUP_LABEL.now}
          </Button>
          <Button
            type="button"
            disabled={busy || dirty || stored.path === null}
            onClick={() => {
              setAsking(true);
            }}
          >
            {MEMORY_BACKUP_LABEL.restore}
          </Button>
        </div>
      </form>
      {backup.status.importFirst && !asking && (
        <div role="group" aria-label="Import first" className="memory-backup-confirm">
          <p>
            The backup of this computer on the remote has entries this memory lacks, as after a
            restore. Import it first; the backups go on afterwards and keep those entries.
          </p>
          <Button
            type="button"
            variant="primary"
            disabled={busy}
            onClick={() => {
              setChosen(backup.branch.replace(/^nullradix-memory\//, ''));
              setAsking(true);
            }}
          >
            Import the backup of this computer
          </Button>{' '}
          <Button
            type="button"
            disabled={busy}
            onClick={() => {
              setForcing(true);
            }}
          >
            Back up anyway
          </Button>
        </div>
      )}
      {forcing && (
        <div role="group" aria-label="Confirm backing up anyway" className="memory-backup-confirm">
          <p>
            The backup goes on without the entries only the remote branch holds. They stay in the
            history of the branch, but not in its newest state, which the import reads.
          </p>
          <div className="form-row">
            <Button
              type="button"
              variant="primary"
              disabled={busy}
              onClick={() => {
                setForcing(false);
                run.mutate(true);
              }}
            >
              Back up anyway
            </Button>
            <Button
              type="button"
              onClick={() => {
                setForcing(false);
              }}
            >
              Cancel
            </Button>
          </div>
        </div>
      )}
      {asking && (
        <div role="group" aria-label="Confirm the import" className="memory-backup-confirm">
          <p>
            Choose the computer whose backup to import. The entries become active and reach prompts
            like any import; entries with the same id are updated, the others are added. A file that
            cannot be imported is skipped.
          </p>
          <BranchChoice
            branches={branches.data}
            pending={branches.isPending}
            failed={branches.isError}
            chosen={chosen}
            onChoose={setChosen}
          />
          <div className="form-row">
            <Button
              type="button"
              variant="primary"
              disabled={busy || chosenBranch(branches.data, chosen) === null}
              onClick={() => {
                setAsking(false);
                restore.mutate(chosenBranch(branches.data, chosen));
              }}
            >
              Import now
            </Button>
            <Button
              type="button"
              onClick={() => {
                setAsking(false);
                setChosen(null);
              }}
            >
              Cancel
            </Button>
          </div>
        </div>
      )}
      <FormError
        message={problemMessage(save.error, MESSAGES, 'Could not save the backup settings.')}
      />
      {(askedForConfirmation(save.error) || askedForConfirmation(run.error)) && <StepUpConfirm />}
      <FormError message={problemMessage(run.error, MESSAGES, 'The backup failed.')} />
      <FormError message={problemMessage(restore.error, MESSAGES, 'Could not import.')} />
      {restore.data && (
        <Alert
          tone="info"
          title={`Imported: ${String(restore.data.added)} added, ${String(restore.data.updated)} updated, ${String(restore.data.unchanged)} unchanged, ${String(restore.data.skipped)} skipped.`}
        >
          {restore.data.skippedSecrets > 0 && (
            <p>{`${String(restore.data.skippedSecrets)} entries were left out because they seem to hold a secret.`}</p>
          )}
        </Alert>
      )}
    </>
  );
}

export function MemoryBackupSection() {
  const backup = useQuery(memoryBackupQuery());
  const label = useSectionLabel('Memory backup');
  return (
    <Panel as="section" className="panel page-section settings-card" {...label}>
      <p className="muted">
        Commits your memory as Markdown files, one per entry, to a branch of this computer in a git
        repository you name: {backup.data?.branch ?? 'nullradix-memory/<computer>'}. Each computer
        has its own branch. On another computer, name a clone of that repository and import the
        branch of the computer you want.
      </p>
      {backup.isPending && (
        <SkeletonGroup label="memory backup" className="skeleton-stack">
          <Skeleton variant="block" height="56px" />
          <Skeleton variant="block" height="56px" />
        </SkeletonGroup>
      )}
      {backup.isError && (
        <Alert
          tone="danger"
          title="Could not load the memory backup."
          onRetry={() => {
            void backup.refetch();
          }}
        />
      )}
      {backup.data && (
        <>
          <Status status={backup.data.status} />
          <Form backup={backup.data} />
        </>
      )}
    </Panel>
  );
}
