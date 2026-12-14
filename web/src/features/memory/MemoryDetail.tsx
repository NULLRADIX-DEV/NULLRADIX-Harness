import { useQuery } from '@tanstack/react-query';
import { useEffect, useId, useRef, useState, type SubmitEvent } from 'react';
import { ApiProblemError } from '../../shared/api/errors';
import { fieldErrors, hasUnplacedProblem } from '../../shared/api/fieldErrors';
import { Alert } from '../../shared/ui/Alert';
import { Badge } from '../../shared/ui/Badge';
import { Button } from '../../shared/ui/Button';
import { Dialog } from '../../shared/ui/Dialog';
import { FieldError, FormError } from '../../shared/ui/FormError';
import { IconButton } from '../../shared/ui/IconButton';
import { Input } from '../../shared/ui/Input';
import { Panel } from '../../shared/ui/Panel';
import { Skeleton, SkeletonGroup } from '../../shared/ui/Skeleton';
import { Tabs, type TabItem } from '../../shared/ui/Tabs';
import { useToast } from '../../shared/ui/Toast';
import { MarkdownView } from '../markdown/lazy';
import { KIND_LABELS, STATE_LABELS } from './filter';
import { MemoryCodeLinks } from './code/MemoryCodeLinks';
import { MemoryHistory } from './history/MemoryHistory';
import { MemoryExtras } from './MemoryExtras';
import { MemoryEditForm } from './MemoryEditForm';
import { memoryProblem } from './messages';
import {
  memoryQuery,
  useArchiveMemory,
  useConfirmMemory,
  useDeleteMemory,
  useRejectMemory,
  useRestoreMemory,
  type Memory,
} from './queries';
import { sourceLabel, STATE_TONES } from './row';
import { ReviewFact } from './upkeep/ReviewFact';
import { memoryUsageQuery } from './usage/queries';
import { usageText } from './usage/usage';
import { useScopeLabel } from './useScopeLabel';

const TIME = new Intl.DateTimeFormat(undefined, { dateStyle: 'medium', timeStyle: 'short' });

type Section = 'entry' | 'code' | 'history';

const SECTIONS: readonly TabItem<Section>[] = [
  { id: 'entry', label: 'Entry' },
  { id: 'code', label: 'Code' },
  { id: 'history', label: 'History' },
];

function DeleteDialog({
  memory,
  busy,
  error,
  onDelete,
  onClose,
}: {
  memory: Memory;
  busy: boolean;
  error: string | null;
  onDelete: () => void;
  onClose: () => void;
}) {
  const titleId = useId();
  const bodyId = useId();
  function submit(event: SubmitEvent<HTMLFormElement>) {
    event.preventDefault();
    if (!busy) onDelete();
  }
  return (
    <Dialog
      labelledBy={titleId}
      describedBy={bodyId}
      role="alertdialog"
      className="panel db-dialog"
      onSubmit={submit}
      onEscape={onClose}
    >
      <h2 id={titleId}>Delete the entry</h2>
      <p id={bodyId}>Delete &quot;{memory.title}&quot; for good? This cannot be undone.</p>
      <FormError message={error} />
      <div className="actions">
        <Button type="submit" variant="danger" disabled={busy}>
          Delete entry
        </Button>
        <Button type="button" autoFocus onClick={onClose}>
          Cancel
        </Button>
      </div>
    </Dialog>
  );
}

function Facts({ memory }: { memory: Memory }) {
  const scopeLabel = useScopeLabel();
  const usage = useQuery(memoryUsageQuery());
  return (
    <dl className="mem-facts">
      <dt>Source</dt>
      <dd>{sourceLabel(memory)}</dd>
      {usage.data !== undefined && (
        <>
          <dt>Use</dt>
          <dd>
            {usageText(usage.data.get(memory.id))}{' '}
            <span className="mem-use-note">Approximate; refreshed on reload or focus.</span>
          </dd>
        </>
      )}
      <dt>Scope</dt>
      <dd>{scopeLabel(memory)}</dd>
      {(memory.validFrom != null || memory.validUntil != null) && (
        <>
          <dt>Valid</dt>
          <dd>
            {memory.validFrom != null && `from ${TIME.format(memory.validFrom)} `}
            {memory.validUntil != null && `until ${TIME.format(memory.validUntil)}`}
          </dd>
        </>
      )}
      {memory.decidedAt != null && (
        <>
          <dt>Decided</dt>
          <dd>
            {TIME.format(memory.decidedAt)}
            {memory.decisionNote != null && memory.decisionNote !== '' && (
              <> - {memory.decisionNote}</>
            )}
          </dd>
        </>
      )}
      {memory.decidedAt == null && memory.decisionNote != null && memory.decisionNote !== '' && (
        <>
          <dt>Note</dt>
          <dd>{memory.decisionNote}</dd>
        </>
      )}
      {memory.state === 'active' && <ReviewFact memory={memory} />}
      <dt>Changed</dt>
      <dd>{TIME.format(memory.updatedAt)}</dd>
    </dl>
  );
}

// The buttons that fit the state of the entry; a reversible change offers Undo.
function Actions({ memory, onDeleted }: { memory: Memory; onDeleted: () => void }) {
  const toast = useToast();
  const noteId = useId();
  const [note, setNote] = useState('');
  const [deleting, setDeleting] = useState(false);
  const noteErrorId = useId();
  // the refusal of the last action, shown where it belongs
  const [problem, setProblem] = useState<unknown>(null);
  const confirm = useConfirmMemory();
  const reject = useRejectMemory();
  const archive = useArchiveMemory();
  const restore = useRestoreMemory();
  // the toast of a failed Undo outlives the entry, so the hook shows it
  const undo = useRestoreMemory((cause) => {
    toast({
      tone: 'danger',
      message: memoryProblem(cause, 'Could not restore the entry.') ?? 'Could not restore.',
    });
  });
  const remove = useDeleteMemory();
  const busy =
    confirm.isPending ||
    reject.isPending ||
    archive.isPending ||
    restore.isPending ||
    remove.isPending;
  const fail = (cause: unknown) => {
    setProblem(cause);
  };
  const noteError = fieldErrors(problem)['note'];
  const error =
    problem !== null && hasUnplacedProblem(problem, ['note'])
      ? memoryProblem(problem, 'Could not change the entry.')
      : null;
  const version = memory.version;
  const trimmed = note.trim();
  const decision =
    trimmed === '' ? { id: memory.id, version } : { id: memory.id, version, note: trimmed };

  function run(action: () => void) {
    setProblem(null);
    action();
  }

  function undoArchive(restoredVersion: number) {
    undo.mutate({ id: memory.id, version: restoredVersion });
  }

  return (
    <div className="mem-actions">
      {memory.state === 'proposed' && (
        <>
          <label className="field" htmlFor={noteId}>
            <span>Note (optional)</span>
            <Input
              id={noteId}
              value={note}
              onChange={setNote}
              disabled={busy}
              aria-invalid={noteError === undefined ? undefined : true}
              {...(noteError === undefined ? {} : { 'aria-describedby': noteErrorId })}
            />
          </label>
          <FieldError id={noteErrorId} message={noteError} />
        </>
      )}
      <div className="actions">
        {memory.state === 'proposed' && (
          <>
            <Button
              type="button"
              variant="primary"
              disabled={busy}
              onClick={() => {
                run(() => {
                  confirm.mutate(decision, {
                    onSuccess: () => {
                      toast({ message: 'Entry confirmed' });
                    },
                    onError: fail,
                  });
                });
              }}
            >
              Confirm
            </Button>
            <Button
              type="button"
              disabled={busy}
              onClick={() => {
                run(() => {
                  reject.mutate(decision, {
                    onSuccess: () => {
                      toast({ message: 'Entry rejected' });
                    },
                    onError: fail,
                  });
                });
              }}
            >
              Reject
            </Button>
          </>
        )}
        {memory.state === 'active' && (
          <Button
            type="button"
            disabled={busy}
            onClick={() => {
              run(() => {
                archive.mutate(
                  { id: memory.id, version },
                  {
                    onSuccess: (archived) => {
                      toast({
                        message: 'Entry archived',
                        action: {
                          label: 'Undo',
                          onAction: () => {
                            undoArchive(archived.version);
                          },
                        },
                      });
                    },
                    onError: fail,
                  },
                );
              });
            }}
          >
            Archive
          </Button>
        )}
        {memory.state === 'archived' && (
          <Button
            type="button"
            disabled={busy}
            onClick={() => {
              run(() => {
                restore.mutate(
                  { id: memory.id, version },
                  {
                    onSuccess: () => {
                      toast({ message: 'Entry restored' });
                    },
                    onError: fail,
                  },
                );
              });
            }}
          >
            Restore
          </Button>
        )}
        <Button
          type="button"
          variant="danger"
          disabled={busy}
          onClick={() => {
            setProblem(null);
            setDeleting(true);
          }}
        >
          Delete
        </Button>
      </div>
      {!deleting && <FormError message={error} />}
      {deleting && (
        <DeleteDialog
          memory={memory}
          busy={remove.isPending}
          error={problem === null ? null : memoryProblem(problem, 'Could not change the entry.')}
          onClose={() => {
            setDeleting(false);
          }}
          onDelete={() => {
            setProblem(null);
            remove.mutate(
              { id: memory.id, version },
              {
                onSuccess: () => {
                  setDeleting(false);
                  toast({ message: 'Entry deleted' });
                  onDeleted();
                },
                onError: fail,
              },
            );
          }}
        />
      )}
    </div>
  );
}

// One entry with its Markdown body, its facts and the actions of its state; `onClose` leaves it.
export function MemoryDetail({
  id,
  onClose,
  onDeleted,
}: {
  id: string;
  onClose: () => void;
  onDeleted: () => void;
}) {
  const [editing, setEditing] = useState(false);
  const [section, setSection] = useState<Section>('entry');
  const entry = useQuery(memoryQuery(id));
  const heading = useRef<HTMLHeadingElement>(null);
  const shown = entry.data !== undefined;
  // below the list width the entry replaces the list: the focus goes along
  useEffect(() => {
    if (shown) heading.current?.focus();
  }, [shown]);
  if (entry.status === 'pending') {
    return (
      <SkeletonGroup label="entry" className="skeleton-stack">
        <Skeleton variant="block" height="32px" />
        <Skeleton variant="block" height="160px" />
      </SkeletonGroup>
    );
  }
  // a failed refetch keeps the entry shown, with an open draft and its conflict choice
  if (entry.data === undefined) {
    const gone = entry.error instanceof ApiProblemError && entry.error.status === 404;
    return (
      <Alert
        tone="danger"
        title={memoryProblem(entry.error, 'Could not load the entry.') ?? 'Could not load.'}
        {...(gone
          ? {}
          : {
              onRetry: () => {
                void entry.refetch();
              },
            })}
      >
        <Button type="button" onClick={onClose}>
          Close
        </Button>
      </Alert>
    );
  }
  const memory = entry.data;
  const stale = entry.isRefetchError
    ? memoryProblem(entry.error, 'Could not load the newest version.')
    : null;
  return (
    <Panel as="article" className="panel mem-detail" aria-label={`Memory entry ${memory.title}`}>
      <header className="mem-detail-head">
        <Badge>{KIND_LABELS[memory.kind]}</Badge>
        <Badge tone={STATE_TONES[memory.state]}>{STATE_LABELS[memory.state]}</Badge>
        {memory.always && <Badge tone="accent">Always</Badge>}
        <span className="mem-head-actions">
          {!editing && memory.state !== 'rejected' && (
            <IconButton
              icon="edit"
              label="Edit"
              type="button"
              onClick={() => {
                setEditing(true);
              }}
            />
          )}
          <IconButton icon="close" label="Close the entry" type="button" onClick={onClose} />
        </span>
      </header>
      {stale !== null && (
        <p className="muted" role="status">
          {stale}
        </p>
      )}
      {editing ? (
        <MemoryEditForm
          memory={memory}
          onDone={() => {
            setEditing(false);
          }}
        />
      ) : (
        <>
          <h2 ref={heading} tabIndex={-1} className="mem-title">
            {memory.title}
          </h2>
          <Tabs
            label="Entry sections"
            tabs={SECTIONS}
            value={section}
            onChange={setSection}
            panelClassName="mem-section"
          >
            {section === 'history' && <MemoryHistory memory={memory} />}
            {section === 'code' && <MemoryCodeLinks memory={memory} />}
            {section === 'entry' && (
              <>
                <Facts memory={memory} />
                {memory.tags.length > 0 && (
                  <span className="chips">
                    {memory.tags.map((tag) => (
                      <span key={tag} className="tag">
                        {tag}
                      </span>
                    ))}
                  </span>
                )}
                <MarkdownView source={memory.body} diagramTitle={memory.title} />
                <MemoryExtras memory={memory} />
                <Actions memory={memory} onDeleted={onDeleted} />
              </>
            )}
          </Tabs>
        </>
      )}
    </Panel>
  );
}
