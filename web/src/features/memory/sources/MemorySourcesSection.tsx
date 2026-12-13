import { useQuery } from '@tanstack/react-query';
import { useId, useRef, useState } from 'react';
import { ApiProblemError } from '../../../shared/api/errors';
import { problemMessage } from '../../../shared/api/problemMessage';
import { Alert } from '../../../shared/ui/Alert';
import { Button } from '../../../shared/ui/Button';
import { EmptyState } from '../../../shared/ui/EmptyState';
import { FormError } from '../../../shared/ui/FormError';
import { IconButton } from '../../../shared/ui/IconButton';
import { Panel } from '../../../shared/ui/Panel';
import { Select, type SelectItem } from '../../../shared/ui/Select';
import { Skeleton, SkeletonGroup } from '../../../shared/ui/Skeleton';
import { Switch } from '../../../shared/ui/Switch';
import { useToast } from '../../../shared/ui/Toast';
import { boardsQuery } from '../../boards/queries';
import { projectsQuery } from '../../projects/queries';
import { FormDialog } from '../../settings/FormDialog';
import { useSectionLabel } from '../../settings/sectionContext';
import { MEMORY_SOURCE_LABEL } from './labels';
import {
  IMPORT_MAX_BYTES,
  downloadMemoryExport,
  memorySourcesQuery,
  useCreateMemorySource,
  useDeleteMemorySource,
  useDiscoverMemorySources,
  useImportMemory,
  useRefreshMemory,
  useResetMemoryDiscovery,
  useSwitchMemorySource,
  useSyncMemorySource,
  type ImportTarget,
  type MemoryDiscovery,
  type MemoryDiscoveryOrigin,
  type MemoryDiscoveryReport,
  type MemoryImport,
  type MemorySource,
  type MemorySourceKind,
  type MemorySync,
} from './queries';
import './memorySources.css';
import '../../settings/listRows.css';

const KIND_TEXT: Record<MemorySourceKind, string> = {
  'claude-md': MEMORY_SOURCE_LABEL.claudeMd,
  'doc-repo': MEMORY_SOURCE_LABEL.docRepo,
  'claude-memory': MEMORY_SOURCE_LABEL.claudeMemory,
  skills: 'Skill folders',
  scripts: 'Script folders',
};

const KIND_HINT: Record<MemorySourceKind, string> = {
  'claude-md': 'Path of one CLAUDE.md. Its entry is a rule that goes into every run of its scope.',
  'doc-repo':
    'Path of a folder. Every .md file below it becomes a doc; .git and node_modules are skipped.',
  'claude-memory':
    'Path of a ~/.claude/projects folder or of one memory folder. MEMORY.md indexes are skipped.',
  skills:
    'Path of a folder of skills. Each subfolder with a SKILL.md becomes a doc tagged skill, with its trigger and the path of the file.',
  scripts:
    'Path of a folder of scripts (.sh, .ps1, .py, .js, .ts, .cmd, .bat). Each file becomes a doc tagged script, with its usage comment and the command to run it.',
};

const ORIGIN_TEXT: Record<MemoryDiscoveryOrigin, string> = {
  'user-claude-md': 'Your CLAUDE.md',
  'repository-claude-md': 'CLAUDE.md in a repository',
  import: 'Imported by another file',
  'claude-memory': 'Claude Code memory folder',
  remember: '.remember folder',
  skills: 'Claude Code skills folder',
};

const KINDS: MemorySourceKind[] = ['claude-md', 'doc-repo', 'claude-memory', 'skills', 'scripts'];

const MESSAGES = {
  'memory-source-exists': 'There is already a source for this path.',
  'memory-source-not-found': 'This source no longer exists.',
  'memory-source-discovered': 'This source was found on its own: switch it off instead.',
  'memory-source-not-discovered': 'This source was added by hand: delete it instead.',
  'memory-discovery-running': 'A search for sources is running right now.',
  'memory-discovery-damaged': 'The saved switches are damaged. Reset them to go on.',
  'memory-sync-running': 'This source is being synced right now.',
  'version-conflict': 'This source changed in the meantime. The list is up to date now.',
  'decision-needs-person': 'Only the person in the app can do this.',
  'memory-import-too-large': 'The file is larger than 64 MiB.',
  'memory-export-too-large':
    'The export is larger than 64 MiB. Narrow it with scope, project or board on the API.',
  'memory-import-invalid': 'The file is not UTF-8 text.',
  'memory-import-name-invalid': 'The name of the file is too long or holds a control character.',
};

const AS_IN_FILE = 'file';
const MARKDOWN_ENDING = /\.(md|markdown)$/i;
const SKIPPED_FOLDERS = ['.git', 'node_modules'];
const FILES_SHOWN = 100;

const GLOBAL = 'global';
const PROJECT_PREFIX = 'project:';
const BOARD_PREFIX = 'board:';

function fieldError(error: unknown, field: string): string | undefined {
  if (!(error instanceof ApiProblemError)) return undefined;
  return error.fields.find((problem) => problem.field === field)?.message;
}

function whenText(millis: number): string {
  return new Date(millis).toLocaleString([], { dateStyle: 'medium', timeStyle: 'short' });
}

function scopeText(source: MemorySource): string {
  if (source.scope === 'global') return 'Everywhere';
  if (source.scope === 'project') return `Project ${source.projectKey ?? ''}`.trim();
  return `Board of ${source.projectKey ?? 'a project'}`;
}

function originText(source: MemorySource): string {
  const found = source.discovery;
  if (found === null || found === undefined) return KIND_TEXT[source.kind];
  const name = found.from?.split(/[\\/]/).pop();
  return found.origin === 'import' && name !== undefined && name !== ''
    ? `Imported by ${name}`
    : ORIGIN_TEXT[found.origin];
}

function countsText(source: MemorySource): string {
  const { active, archived } = source.entries;
  return archived > 0
    ? `${String(active)} active, ${String(archived)} archived`
    : `${String(active)} active`;
}

/** The skipped places counted by reason, such as `3 skipped: 2 temp, 1 empty`. */
function skippedText(skipped: MemoryDiscoveryReport['skipped']): string {
  const counts = new Map<string, number>();
  for (const { reason } of skipped) counts.set(reason, (counts.get(reason) ?? 0) + 1);
  const reasons = [...counts].map(([reason, count]) => `${String(count)} ${reason}`);
  return `${String(skipped.length)} skipped: ${reasons.join(', ')}`;
}

function discoveryText(found: MemoryDiscoveryReport): string {
  const parts = [`${String(found.found)} found`, `${String(found.added)} new`];
  if (found.missing > 0) parts.push(`${String(found.missing)} gone`);
  if (found.skipped.length > 0) parts.push(skippedText(found.skipped));
  return `Search done: ${parts.join(', ')}.`;
}

function syncText(sync: MemorySync): string {
  const parts = [
    `${String(sync.added)} added`,
    `${String(sync.updated)} updated`,
    `${String(sync.unchanged)} unchanged`,
  ];
  if (sync.archived > 0) parts.push(`${String(sync.archived)} archived`);
  if (sync.restored > 0) parts.push(`${String(sync.restored)} restored`);
  if (sync.skipped > 0) parts.push(`${String(sync.skipped)} skipped`);
  if (sync.skippedSecrets > 0) parts.push(`${String(sync.skippedSecrets)} skipped for secrets`);
  return `Synced: ${parts.join(', ')}.`;
}

function importText(done: MemoryImport): string {
  const secrets =
    done.skippedSecrets > 0 ? `, ${String(done.skippedSecrets)} skipped for secrets` : '';
  return (
    `Imported: ${String(done.added)} added, ${String(done.updated)} updated, ` +
    `${String(done.unchanged)} unchanged, ${String(done.skipped)} skipped${secrets}.`
  );
}

// What importing a list of files did, summed.
interface ImportOutcome {
  report: MemoryImport;
  files: number;
  failed: number;
  firstError: string | null;
}

// A retry after a refused target adds to what went through before.
function addOutcomes(a: ImportOutcome, b: ImportOutcome): ImportOutcome {
  return {
    report: {
      added: a.report.added + b.report.added,
      updated: a.report.updated + b.report.updated,
      unchanged: a.report.unchanged + b.report.unchanged,
      skipped: a.report.skipped + b.report.skipped,
      skippedSecrets: a.report.skippedSecrets + b.report.skippedSecrets,
    },
    files: a.files + b.files,
    failed: a.failed + b.failed,
    firstError: a.firstError ?? b.firstError,
  };
}

interface PickedFile {
  // the relative path, size and change time: two picks of one path stay apart when they differ
  key: string;
  path: string;
  file: File;
}

function pathOf(file: File): string {
  return file.webkitRelativePath === '' ? file.name : file.webkitRelativePath;
}

// A Markdown file of a picked folder that is not below .git or node_modules.
function folderMarkdown(file: File): boolean {
  const folders = pathOf(file).split('/').slice(0, -1);
  return MARKDOWN_ENDING.test(file.name) && !folders.some((name) => SKIPPED_FOLDERS.includes(name));
}

// The scope field as the request names it.
function scopeBody(choice: string): ImportTarget {
  if (choice.startsWith(PROJECT_PREFIX)) {
    return { scope: 'project', project: choice.slice(PROJECT_PREFIX.length) };
  }
  if (choice.startsWith(BOARD_PREFIX)) {
    return { scope: 'board', board: choice.slice(BOARD_PREFIX.length) };
  }
  return { scope: 'global' };
}

// Everywhere, the projects and the boards, as the select of a scope offers them.
function useScopeOptions(): SelectItem[] {
  const projects = useQuery(projectsQuery());
  const boards = useQuery(boardsQuery());
  return [
    { value: GLOBAL, label: 'Everywhere' },
    {
      label: 'Project',
      options: (projects.data ?? []).map((project) => ({
        value: `${PROJECT_PREFIX}${project.key}`,
        label: `${project.key} - ${project.name}`,
      })),
    },
    {
      label: 'Board',
      options: (boards.data ?? []).map((board) => ({
        value: `${BOARD_PREFIX}${board.id}`,
        label: `${board.projectKey} / ${board.name}`,
      })),
    },
  ].filter((item) => !('options' in item) || item.options.length > 0);
}

function AddDialog({ onClose }: { onClose: () => void }) {
  const hintId = useId();
  const kindErrorId = useId();
  const scopeErrorId = useId();
  const [kind, setKind] = useState<MemorySourceKind>('doc-repo');
  const [path, setPath] = useState('');
  const [scope, setScope] = useState(GLOBAL);
  const options = useScopeOptions();
  const create = useCreateMemorySource();
  const pathError = fieldError(create.error, 'path');
  const kindError = fieldError(create.error, 'kind');
  const scopeError =
    fieldError(create.error, 'scope') ??
    fieldError(create.error, 'project') ??
    fieldError(create.error, 'board');
  return (
    <FormDialog
      title={MEMORY_SOURCE_LABEL.add}
      hint="Entries are made from the files and kept up to date every 10 minutes."
      submitLabel={MEMORY_SOURCE_LABEL.add}
      wide
      ready={path.trim() !== ''}
      pending={create.isPending}
      dirty={path !== ''}
      onSubmit={() => {
        create.mutate({ kind, path: path.trim(), ...scopeBody(scope) }, { onSuccess: onClose });
      }}
      onClose={onClose}
    >
      <label className="field">
        <span>{MEMORY_SOURCE_LABEL.kind}</span>
        <Select
          value={kind}
          aria-describedby={kindError === undefined ? undefined : kindErrorId}
          aria-invalid={kindError === undefined ? undefined : true}
          onChange={(value) => {
            setKind(value as MemorySourceKind);
          }}
          options={KINDS.map((value) => ({ value, label: KIND_TEXT[value] }))}
        />
      </label>
      {kindError !== undefined && (
        <p id={kindErrorId} className="form-error">
          {kindError}
        </p>
      )}
      <label className="field">
        <span>{MEMORY_SOURCE_LABEL.path}</span>
        <input
          className="mono"
          value={path}
          autoComplete="off"
          spellCheck={false}
          placeholder="/home/anna/project/docs"
          aria-describedby={hintId}
          aria-invalid={pathError === undefined ? undefined : true}
          onChange={(event) => {
            setPath(event.target.value);
          }}
        />
      </label>
      <p id={hintId} className="setting-hint">
        {pathError ?? KIND_HINT[kind]}
      </p>
      <label className="field">
        <span>{MEMORY_SOURCE_LABEL.scope}</span>
        <Select
          value={scope}
          aria-describedby={scopeError === undefined ? undefined : scopeErrorId}
          aria-invalid={scopeError === undefined ? undefined : true}
          onChange={setScope}
          options={options}
        />
      </label>
      {scopeError !== undefined && (
        <p id={scopeErrorId} className="form-error">
          {scopeError}
        </p>
      )}
      <FormError
        message={
          pathError === undefined && kindError === undefined && scopeError === undefined
            ? problemMessage(create.error, MESSAGES, 'Could not add the source.')
            : null
        }
      />
    </FormDialog>
  );
}

function ResetDialog({ onClose }: { onClose: () => void }) {
  const reset = useResetMemoryDiscovery();
  return (
    <FormDialog
      title="Reset the saved switches"
      hint="Found sources are removed and found again; your switches are lost, so sources you switched off come back on. If the saved switches cannot be read, found sources stay as they are, like ones you added by hand."
      submitLabel="Reset"
      danger
      ready
      pending={reset.isPending}
      onSubmit={() => {
        reset.mutate(undefined, { onSuccess: onClose });
      }}
      onClose={onClose}
    >
      <FormError
        message={problemMessage(reset.error, MESSAGES, 'Could not reset the saved switches.')}
      />
    </FormDialog>
  );
}

function DeleteDialog({ source, onClose }: { source: MemorySource; onClose: () => void }) {
  const remove = useDeleteMemorySource();
  return (
    <FormDialog
      title={`Delete the source ${source.path}`}
      hint="The entries made from it stay as they are; they are no longer updated."
      submitLabel="Delete"
      danger
      ready
      pending={remove.isPending}
      onSubmit={() => {
        remove.mutate({ id: source.id, version: source.version }, { onSuccess: onClose });
      }}
      onClose={onClose}
    >
      <FormError message={problemMessage(remove.error, MESSAGES, 'Could not delete the source.')} />
    </FormDialog>
  );
}

function pendingNote(found: MemoryDiscovery): string {
  const projects = found.pendingProjects.join(', ');
  if (!found.enabled) {
    return `Imported from outside the repository of ${projects}; switch on to use.`;
  }
  return found.counted
    ? `Also imported from outside the repository of ${projects}; not used there until you approve.`
    : `Not used: only imported from outside the repository of ${projects}; approve to use it there.`;
}

function Row({ source }: { source: MemorySource }) {
  const [deleting, setDeleting] = useState(false);
  const sync = useSyncMemorySource();
  const toggle = useSwitchMemorySource();
  const toast = useToast();
  const switchId = useId();
  const found = source.discovery;
  const discovered = found !== null && found !== undefined;
  const on = !discovered || found.enabled;
  return (
    <li className="memory-source-row record-row">
      <div className="memory-source-line record-line">
        <strong className="record-title mono">{source.path}</strong>
        <span className="record-meta">
          <span>{originText(source)}</span>
          <span>{scopeText(source)}</span>
          <span>{countsText(source)}</span>
          <span>
            {source.lastSyncedAt === null || source.lastSyncedAt === undefined
              ? 'Not synced yet'
              : `Synced ${whenText(source.lastSyncedAt)}`}
          </span>
        </span>
        <span className="record-actions">
          {discovered && (
            <span className="memory-source-switch">
              <label htmlFor={switchId}>{MEMORY_SOURCE_LABEL.enabled}</label>
              <Switch
                id={switchId}
                aria-label={`${MEMORY_SOURCE_LABEL.enabled} ${source.path}`}
                checked={on}
                disabled={toggle.isPending}
                onChange={(enabled) => {
                  toggle.mutate({
                    id: source.id,
                    enabled,
                    approve: enabled ? found.pendingProjects : undefined,
                  });
                }}
              />
              {toggle.isPending && (
                <span role="status" className="memory-source-pending">
                  Updating...
                </span>
              )}
            </span>
          )}
          <Button
            variant="ghost"
            className="small"
            disabled={sync.isPending || !on}
            aria-label={`${MEMORY_SOURCE_LABEL.syncNow} ${source.path}`}
            onClick={() => {
              sync.mutate(source.id, {
                onSuccess: (done) => {
                  toast({ message: syncText(done), tone: 'success' });
                },
              });
            }}
          >
            {MEMORY_SOURCE_LABEL.syncNow}
          </Button>
          {(!discovered || !found.found) && (
            <IconButton
              icon="remove"
              variant="ghost"
              aria-haspopup="dialog"
              label={`${MEMORY_SOURCE_LABEL.remove} ${source.path}`}
              onClick={() => {
                setDeleting(true);
              }}
            />
          )}
        </span>
      </div>
      {discovered && !found.found && (
        <p className="muted memory-source-note">
          Not found any more. Its entries are archived, except ones you restored, and come back if
          the file returns.
        </p>
      )}
      {discovered && found.found && found.pendingProjects.length > 0 && (
        <p className="muted memory-source-note">
          {pendingNote(found)}
          {found.enabled && (
            <Button
              onClick={() => {
                toggle.mutate({ id: source.id, enabled: true, approve: found.pendingProjects });
              }}
            >
              {MEMORY_SOURCE_LABEL.approve}
            </Button>
          )}
        </p>
      )}
      {discovered && found.found && !found.enabled && found.pendingProjects.length === 0 && (
        <p className="muted memory-source-note">
          Switched off: its entries are archived, except ones you restored, until you switch it on.
        </p>
      )}
      {source.lastError !== null && source.lastError !== undefined && (
        <p className="form-error memory-source-error">Last sync: {source.lastError}</p>
      )}
      <FormError message={problemMessage(sync.error, MESSAGES, 'Could not sync the source.')} />
      <FormError message={problemMessage(toggle.error, MESSAGES, 'Could not switch the source.')} />
      {deleting && (
        <DeleteDialog
          source={source}
          onClose={() => {
            setDeleting(false);
          }}
        />
      )}
    </li>
  );
}

function ImportDialog({
  onClose,
  onReport,
}: {
  onClose: () => void;
  onReport: (outcome: ImportOutcome) => void;
}) {
  const hintId = useId();
  const targetErrorId = useId();
  // nothing is chosen at first, so a repository's CLAUDE.md never lands everywhere by accident
  const [choice, setChoice] = useState('');
  const [picked, setPicked] = useState<PickedFile[]>([]);
  const [progress, setProgress] = useState<number | null>(null);
  const [targetError, setTargetError] = useState<string | null>(null);
  const files = useRef<HTMLInputElement>(null);
  const folder = useRef<HTMLInputElement>(null);
  const options = useScopeOptions();
  const upload = useImportMemory();
  const refresh = useRefreshMemory();

  function add(list: FileList | null, keep: (file: File) => boolean) {
    const added = Array.from(list ?? []).filter(keep);
    setPicked((current) => {
      const byKey = new Map(current.map((item) => [item.key, item]));
      for (const file of added) {
        const path = pathOf(file);
        const key = JSON.stringify([path, file.size, file.lastModified]);
        byKey.set(key, { key, path, file });
      }
      return [...byKey.values()];
    });
  }

  async function run() {
    const target: ImportTarget | undefined = choice === AS_IN_FILE ? undefined : scopeBody(choice);
    const outcome: ImportOutcome = {
      report: { added: 0, updated: 0, unchanged: 0, skipped: 0, skippedSecrets: 0 },
      files: picked.length,
      failed: 0,
      firstError: null,
    };
    const succeeded = new Set<string>();
    const fail = (path: string, message: string) => {
      outcome.failed += 1;
      outcome.firstError ??= `${path}: ${message}`;
    };
    setTargetError(null);
    for (const [index, { key, path, file }] of picked.entries()) {
      setProgress(index + 1);
      if (file.size > IMPORT_MAX_BYTES) {
        fail(path, MESSAGES['memory-import-too-large']);
        continue;
      }
      try {
        const done = await upload.mutateAsync({ file, name: path, target });
        outcome.report.added += done.added;
        outcome.report.updated += done.updated;
        outcome.report.unchanged += done.unchanged;
        outcome.report.skipped += done.skipped;
        outcome.report.skippedSecrets += done.skippedSecrets;
        succeeded.add(key);
      } catch (error) {
        const refused =
          fieldError(error, 'scope') ?? fieldError(error, 'project') ?? fieldError(error, 'board');
        if (refused !== undefined) {
          // the target is refused for every file: stop and let the person choose another
          setTargetError(refused);
          setProgress(null);
          void refresh();
          // what went through is reported and not sent again; failed files stay for the retry
          setPicked((current) => current.filter((item) => !succeeded.has(item.key)));
          if (succeeded.size > 0) {
            onReport({ ...outcome, files: succeeded.size, failed: 0, firstError: null });
          }
          return;
        }
        fail(path, problemMessage(error, MESSAGES, 'Could not import the file.') ?? '');
      }
    }
    void refresh();
    onReport(outcome);
    onClose();
  }

  return (
    <FormDialog
      title={MEMORY_SOURCE_LABEL.importMarkdown}
      hint="Pick files or a folder. Each file becomes one entry; an export document brings its own entries."
      submitLabel="Import"
      wide
      ready={picked.length > 0 && choice !== ''}
      pending={progress !== null}
      dirty={picked.length > 0}
      onSubmit={() => {
        void run();
      }}
      onClose={onClose}
    >
      <label className="field">
        <span>{MEMORY_SOURCE_LABEL.importTarget}</span>
        <Select
          value={choice}
          placeholder="Choose where the entries go"
          locked={progress !== null}
          aria-describedby={targetError === null ? hintId : `${hintId} ${targetErrorId}`}
          aria-invalid={targetError === null ? undefined : true}
          onChange={(value) => {
            setTargetError(null);
            setChoice(value);
          }}
          options={[{ value: AS_IN_FILE, label: 'As in the file' }, ...options]}
        />
      </label>
      {targetError !== null && (
        <p id={targetErrorId} className="form-error">
          {targetError}
        </p>
      )}
      <p id={hintId} className="setting-hint">
        As in the file: exports keep their scopes, other files go everywhere. A project or board
        gets a copy of every exported entry, and a second import updates that copy.
      </p>
      <div className="form-row">
        <Button
          disabled={progress !== null}
          onClick={() => {
            files.current?.click();
          }}
        >
          Choose files
        </Button>
        <Button
          disabled={progress !== null}
          onClick={() => {
            folder.current?.click();
          }}
        >
          Choose folder
        </Button>
        {picked.length > 0 && (
          <Button
            variant="ghost"
            disabled={progress !== null}
            onClick={() => {
              setPicked([]);
            }}
          >
            Clear
          </Button>
        )}
        <input
          ref={files}
          type="file"
          multiple
          className="visually-hidden"
          accept=".md,.markdown,text/markdown,text/plain"
          aria-label="Markdown files to import"
          aria-hidden="true"
          tabIndex={-1}
          onChange={(event) => {
            add(event.target.files, () => true);
            event.target.value = '';
          }}
        />
        <input
          ref={folder}
          type="file"
          multiple
          className="visually-hidden"
          aria-label="Folder to import"
          aria-hidden="true"
          tabIndex={-1}
          {...{ webkitdirectory: '' }}
          onChange={(event) => {
            add(event.target.files, folderMarkdown);
            event.target.value = '';
          }}
        />
      </div>
      {picked.length > 0 && (
        <>
          <p className="setting-hint">
            {picked.length === 1 ? '1 file selected' : `${String(picked.length)} files selected`}
          </p>
          <ul className="memory-import-files mono" aria-label="Selected files">
            {picked.slice(0, FILES_SHOWN).map((item) => (
              <li key={item.key}>{item.path}</li>
            ))}
            {picked.length > FILES_SHOWN && (
              <li>{`and ${String(picked.length - FILES_SHOWN)} more`}</li>
            )}
          </ul>
        </>
      )}
      <p role="status" className="setting-hint">
        {progress === null ? '' : `Importing ${String(progress)} of ${String(picked.length)}`}
      </p>
    </FormDialog>
  );
}

function Transfer() {
  const [exportError, setExportError] = useState<unknown>(null);
  const [done, setDone] = useState<ImportOutcome | null>(null);
  const [importing, setImporting] = useState(false);
  return (
    <div className="memory-transfer">
      <h3 className="memory-transfer-title">Markdown</h3>
      <p className="muted">
        Export keeps every entry that is not rejected in one Markdown file. Import takes export
        files, which update the entries they name by id and add the others, and plain Markdown files
        or whole folders, where each file becomes one entry and a second import of a file from a
        folder updates its text and title. Choose where the entries go: as in the file, everywhere,
        or one project or board, which gets a copy of every exported entry.
      </p>
      <div className="form-row">
        <Button
          onClick={() => {
            setExportError(null);
            downloadMemoryExport().catch(setExportError);
          }}
        >
          {MEMORY_SOURCE_LABEL.exportMarkdown}
        </Button>
        <Button
          aria-haspopup="dialog"
          onClick={() => {
            setDone(null);
            setImporting(true);
          }}
        >
          {MEMORY_SOURCE_LABEL.importMarkdown}
        </Button>
      </div>
      <FormError message={problemMessage(exportError, MESSAGES, 'Could not export the entries.')} />
      {done && (
        <Alert tone={done.failed > 0 ? 'warning' : 'info'} title={importText(done.report)}>
          {done.failed > 0 && (
            <p>
              {`${String(done.failed)} of ${String(done.files)} files failed. First error: ${done.firstError ?? ''}`}
            </p>
          )}
          {done.report.skipped > 0 && (
            <p>
              Skipped entries were damaged or invalid blocks, rejected entries, MEMORY.md indexes or
              empty files.
            </p>
          )}
          {done.report.skippedSecrets > 0 && (
            <p>
              Entries skipped for secrets seem to hold a key, token, private key or password. Remove
              it from the text and import again.
            </p>
          )}
        </Alert>
      )}
      {importing && (
        <ImportDialog
          onClose={() => {
            setImporting(false);
          }}
          onReport={(outcome) => {
            setDone((earlier) => (earlier === null ? outcome : addOutcomes(earlier, outcome)));
          }}
        />
      )}
    </div>
  );
}

export function MemorySourcesSection() {
  const sources = useQuery(memorySourcesQuery());
  const items = sources.data?.items ?? [];
  const damaged = sources.data?.discoveryDamaged === true;
  const label = useSectionLabel('Memory sources');
  const [adding, setAdding] = useState(false);
  const [resetting, setResetting] = useState(false);
  const discover = useDiscoverMemorySources();
  const toast = useToast();
  return (
    <Panel as="section" className="panel page-section settings-card" {...label}>
      <div className="settings-card-head">
        <p className="muted">
          Files and folders whose files become memory entries. Your CLAUDE.md, the CLAUDE.md files
          of each project repository with the files they import, and the Claude Code memory and
          .remember folders and skill folders of a project are found on their own at start and every
          10 minutes; switch any of them off. You can add more by hand, such as a folder of scripts.
          They sync at the same times and on demand; a changed file replaces the title and text of
          its entry but keeps your tags, scope and kind.
        </p>
        <span className="memory-source-head-actions">
          <Button
            disabled={discover.isPending || damaged}
            onClick={() => {
              discover.mutate(undefined, {
                onSuccess: (done) => {
                  toast({ message: discoveryText(done), tone: 'success' });
                },
              });
            }}
          >
            {MEMORY_SOURCE_LABEL.discover}
          </Button>
          <IconButton
            icon="add"
            label={MEMORY_SOURCE_LABEL.add}
            variant="primary"
            aria-haspopup="dialog"
            onClick={() => {
              setAdding(true);
            }}
          />
        </span>
      </div>
      <FormError
        message={problemMessage(discover.error, MESSAGES, 'Could not search for sources.')}
      />
      {damaged && (
        <div className="memory-source-damaged" role="alert">
          <span>Saved switches are damaged; Find sources is off.</span>
          <Button
            onClick={() => {
              setResetting(true);
            }}
          >
            {MEMORY_SOURCE_LABEL.reset}
          </Button>
        </div>
      )}
      {sources.isPending && (
        <SkeletonGroup label="memory sources" className="skeleton-stack">
          <Skeleton variant="block" height="56px" />
          <Skeleton variant="block" height="56px" />
        </SkeletonGroup>
      )}
      {sources.isError && (
        <Alert
          tone="danger"
          title="Could not load the memory sources."
          onRetry={() => {
            void sources.refetch();
          }}
        />
      )}
      {sources.data && items.length === 0 && (
        <EmptyState
          title="No memory sources yet."
          hint="Add a CLAUDE.md or a folder to turn its files into memory entries."
        />
      )}
      {items.length > 0 && (
        <ul className="memory-source-list record-list" aria-label="Memory sources">
          {items.map((source) => (
            <Row key={source.id} source={source} />
          ))}
        </ul>
      )}
      <Transfer />
      {adding && (
        <AddDialog
          onClose={() => {
            setAdding(false);
          }}
        />
      )}
      {resetting && (
        <ResetDialog
          onClose={() => {
            setResetting(false);
          }}
        />
      )}
    </Panel>
  );
}
