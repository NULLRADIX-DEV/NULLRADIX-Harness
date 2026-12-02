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
  useImportMemory,
  useSyncMemorySource,
  type CreateMemorySourceInput,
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
};

const KIND_HINT: Record<MemorySourceKind, string> = {
  'claude-md': 'Path of one CLAUDE.md. Its entry is a rule that goes into every run of its scope.',
  'doc-repo':
    'Path of a folder. Every .md file below it becomes a doc; .git and node_modules are skipped.',
  'claude-memory':
    'Path of a ~/.claude/projects folder or of one memory folder. MEMORY.md indexes are skipped.',
};

const KINDS = Object.keys(KIND_TEXT) as MemorySourceKind[];

const MESSAGES = {
  'memory-source-exists': 'There is already a source for this path.',
  'memory-source-not-found': 'This source no longer exists.',
  'memory-sync-running': 'This source is being synced right now.',
  'version-conflict': 'This source changed in the meantime. The list is up to date now.',
  'decision-needs-person': 'Only the person in the app can do this.',
  'memory-import-too-large': 'The file is larger than 64 MiB.',
  'memory-export-too-large':
    'The export is larger than 64 MiB. Narrow it with scope, project or board on the API.',
  'memory-import-invalid': 'The file is not UTF-8 text.',
};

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

function syncText(sync: MemorySync): string {
  const parts = [
    `${String(sync.added)} added`,
    `${String(sync.updated)} updated`,
    `${String(sync.unchanged)} unchanged`,
  ];
  if (sync.archived > 0) parts.push(`${String(sync.archived)} archived`);
  if (sync.restored > 0) parts.push(`${String(sync.restored)} restored`);
  if (sync.skipped > 0) parts.push(`${String(sync.skipped)} skipped`);
  return `Synced: ${parts.join(', ')}.`;
}

function importText(done: MemoryImport): string {
  return (
    `Imported: ${String(done.added)} added, ${String(done.updated)} updated, ` +
    `${String(done.unchanged)} unchanged, ${String(done.skipped)} skipped.`
  );
}

// The scope field as the request names it.
function scopeBody(choice: string): Pick<CreateMemorySourceInput, 'scope' | 'project' | 'board'> {
  if (choice.startsWith(PROJECT_PREFIX)) {
    return { scope: 'project', project: choice.slice(PROJECT_PREFIX.length) };
  }
  if (choice.startsWith(BOARD_PREFIX)) {
    return { scope: 'board', board: choice.slice(BOARD_PREFIX.length) };
  }
  return { scope: 'global' };
}

function AddDialog({ onClose }: { onClose: () => void }) {
  const hintId = useId();
  const kindErrorId = useId();
  const scopeErrorId = useId();
  const [kind, setKind] = useState<MemorySourceKind>('doc-repo');
  const [path, setPath] = useState('');
  const [scope, setScope] = useState(GLOBAL);
  const projects = useQuery(projectsQuery());
  const boards = useQuery(boardsQuery());
  const create = useCreateMemorySource();
  const pathError = fieldError(create.error, 'path');
  const kindError = fieldError(create.error, 'kind');
  const scopeError =
    fieldError(create.error, 'scope') ??
    fieldError(create.error, 'project') ??
    fieldError(create.error, 'board');
  const options: SelectItem[] = [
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

function Row({ source }: { source: MemorySource }) {
  const [deleting, setDeleting] = useState(false);
  const sync = useSyncMemorySource();
  const toast = useToast();
  return (
    <li className="memory-source-row record-row">
      <div className="memory-source-line record-line">
        <strong className="record-title mono">{source.path}</strong>
        <span className="record-meta">
          <span>{KIND_TEXT[source.kind]}</span>
          <span>{scopeText(source)}</span>
          <span>
            {source.lastSyncedAt === null || source.lastSyncedAt === undefined
              ? 'Not synced yet'
              : `Synced ${whenText(source.lastSyncedAt)}`}
          </span>
        </span>
        <span className="record-actions">
          <Button
            variant="ghost"
            className="small"
            disabled={sync.isPending}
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
          <IconButton
            icon="remove"
            variant="ghost"
            aria-haspopup="dialog"
            label={`${MEMORY_SOURCE_LABEL.remove} ${source.path}`}
            onClick={() => {
              setDeleting(true);
            }}
          />
        </span>
      </div>
      {source.lastError !== null && source.lastError !== undefined && (
        <p className="form-error memory-source-error">Last sync: {source.lastError}</p>
      )}
      <FormError message={problemMessage(sync.error, MESSAGES, 'Could not sync the source.')} />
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

function Transfer() {
  const [exportError, setExportError] = useState<unknown>(null);
  const [done, setDone] = useState<MemoryImport | null>(null);
  const [tooLarge, setTooLarge] = useState(false);
  const input = useRef<HTMLInputElement>(null);
  const upload = useImportMemory();
  return (
    <div className="memory-transfer">
      <h3 className="memory-transfer-title">Markdown</h3>
      <p className="muted">
        Export keeps every entry that is not rejected in one Markdown file. Import updates the
        entries it names by id and adds the others as active entries.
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
          disabled={upload.isPending}
          onClick={() => {
            input.current?.click();
          }}
        >
          {MEMORY_SOURCE_LABEL.importMarkdown}
        </Button>
        <input
          ref={input}
          type="file"
          className="visually-hidden"
          accept=".md,.markdown,text/markdown,text/plain"
          aria-label="Markdown file to import"
          tabIndex={-1}
          onChange={(event) => {
            const file = event.target.files?.[0];
            event.target.value = '';
            if (file === undefined) return;
            setDone(null);
            setTooLarge(file.size > IMPORT_MAX_BYTES);
            if (file.size > IMPORT_MAX_BYTES) return;
            upload.mutate(file, { onSuccess: setDone });
          }}
        />
      </div>
      <FormError message={problemMessage(exportError, MESSAGES, 'Could not export the entries.')} />
      <FormError message={tooLarge ? MESSAGES['memory-import-too-large'] : null} />
      <FormError message={problemMessage(upload.error, MESSAGES, 'Could not import the file.')} />
      {done && (
        <Alert tone="info" title={importText(done)}>
          {done.skipped > 0 &&
            'Skipped blocks were damaged, named something invalid or a rejected entry.'}
        </Alert>
      )}
    </div>
  );
}

export function MemorySourcesSection() {
  const sources = useQuery(memorySourcesQuery());
  const items = sources.data ?? [];
  const label = useSectionLabel('Memory sources');
  const [adding, setAdding] = useState(false);
  return (
    <Panel as="section" className="panel page-section settings-card" {...label}>
      <div className="settings-card-head">
        <p className="muted">
          Files and folders whose Markdown becomes memory entries: a CLAUDE.md, a folder of docs or
          the memory folders of Claude Code. They sync at start, every 10 minutes and on demand; a
          changed file replaces the title and text of its entry but keeps your tags, scope and kind.
        </p>
        <IconButton
          icon="add"
          label={MEMORY_SOURCE_LABEL.add}
          variant="primary"
          aria-haspopup="dialog"
          onClick={() => {
            setAdding(true);
          }}
        />
      </div>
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
    </Panel>
  );
}
