import { useQuery, useQueryClient } from '@tanstack/react-query';
import { useEffect, useId, useState, type SubmitEvent } from 'react';
import { ApiProblemError } from '../../../shared/api/errors';
import { problemMessage } from '../../../shared/api/problemMessage';
import { Button } from '../../../shared/ui/Button';
import { ConflictChoice } from '../../../shared/ui/ConflictChoice';
import { Dialog } from '../../../shared/ui/Dialog';
import { DiscardPrompt } from '../../../shared/ui/DiscardPrompt';
import { useToast } from '../../../shared/ui/Toast';
import type { EditStart } from '../editTarget';
import { isDocChanged, reloadDocFile, useWriteSection } from '../queries';
import { hasChange, lineDiff } from './lineDiff';
import {
  GONE_MESSAGE,
  MANY_MESSAGE,
  INSTRUCTION_MAX,
  applyProblem,
  cancelProblem,
  instructionProblem,
  isOver,
  isRunning,
  startProblem,
} from './messages';
import { docRevisionQuery, useCancelRevision, useStartRevision } from './queries';
import { findLines } from './relocate';
import {
  forgetRevision,
  keepRevision,
  storedRevision,
  useStoredRevision,
  type StoredRevision,
} from './reviseStore';
import {
  FailedStep,
  InstructionStep,
  LoadFailedStep,
  LoadingStep,
  ReviewStep,
  RunningPrompt,
  WaitingStep,
  instructionLength,
} from './ReviseSteps';
import './revise.css';

const CHANGED = 'The document changed meanwhile.';

export type ReviseOpening =
  // lines the person picked in the document
  | { kind: 'new'; path: string; start: EditStart }
  // the revision this browser kept for the board
  | { kind: 'resume'; revision: StoredRevision };

// The lines the instruction step is about, and the text they were read from.
interface Basis {
  path: string;
  startLine: number;
  endLine: number;
  original: string;
  hash: string;
}

function basisOf(opening: ReviseOpening): Basis {
  if (opening.kind === 'resume') return opening.revision;
  const { range, text, hash } = opening.start;
  return {
    path: opening.path,
    startLine: range.startLine,
    endLine: range.endLine,
    original: text,
    hash,
  };
}

// The daemon trims the end of the answer; the lines it replaces keep the newlines they end on.
function proposalFor(proposal: string | null | undefined, original: string): string {
  let end = original.length;
  while (end > 0 && original[end - 1] === '\n') end -= 1;
  return (proposal ?? '').trimEnd() + original.slice(end);
}

function isGone(error: unknown): boolean {
  return error instanceof ApiProblemError && error.status === 404;
}

type Leaving = 'running' | 'close' | 'again';

// Claude proposes new text for lines of a document; nothing is written before Apply.
export function ReviseDialog({
  projectId,
  boardId,
  opening,
  onApplied,
  onClose,
}: {
  projectId: string;
  boardId: string;
  opening: ReviseOpening;
  // the document with the applied text is to be shown
  onApplied: (path: string) => void;
  onClose: () => void;
}) {
  const titleId = useId();
  const hintId = useId();
  const client = useQueryClient();
  const toast = useToast();
  const [basis, setBasis] = useState(() => basisOf(opening));
  // the start answer; the daemon gives the hash and the original lines only then
  const [revision, setRevision] = useState<StoredRevision | null>(
    opening.kind === 'resume' ? opening.revision : null,
  );
  const [instruction, setInstruction] = useState(
    opening.kind === 'resume' ? opening.revision.instruction : '',
  );
  const [edit, setEdit] = useState<{ runId: string; text: string } | null>(null);
  const [leaving, setLeaving] = useState<Leaving | null>(null);
  const [reloading, setReloading] = useState(false);
  const [reloadProblem, setReloadProblem] = useState<string | null>(null);
  const [reloaded, setReloaded] = useState<string | null>(null);
  const keptRevision = useStoredRevision(boardId);
  const start = useStartRevision();
  const cancel = useCancelRevision();
  const write = useWriteSection();
  const query = useQuery({
    ...docRevisionQuery(revision?.runId ?? ''),
    enabled: revision !== null,
  });
  const run = revision === null ? undefined : query.data;
  // a run the daemon does not know or that was cancelled has nothing to show
  const stale = revision !== null && (isGone(query.error) || run?.state === 'cancelled');
  const active = stale ? null : revision;
  const shown = stale ? undefined : run;
  const lines = revision ?? basis;

  useEffect(() => {
    if (stale) forgetRevision(boardId, revision.runId);
  }, [stale, revision, boardId]);

  const initial = shown?.state === 'ready' ? proposalFor(shown.proposal, lines.original) : '';
  if (shown?.state === 'ready' && edit?.runId !== shown.runId) {
    setEdit({ runId: shown.runId, text: initial });
  }
  const text = shown?.state === 'ready' && edit?.runId === shown.runId ? edit.text : '';
  const edited = shown?.state === 'ready' && text !== initial;
  const typed = active === null && instructionLength(instruction) > 0;
  const pending = start.isPending || cancel.isPending || write.isPending;
  const conflict = active === null ? isDocChanged(start.error) : isDocChanged(write.error);
  // the question belongs to the step it was asked in: a run that moved on takes it along
  if (leaving === 'running' && shown?.state !== 'running') setLeaving(null);
  if (leaving !== null && leaving !== 'running' && active === null && !typed) setLeaving(null);

  function forget() {
    if (revision !== null) forgetRevision(boardId, revision.runId);
  }

  // back to the instruction on the lines of the last start, the text kept
  function toInstruction() {
    if (revision !== null) {
      setBasis({
        path: revision.path,
        startLine: revision.startLine,
        endLine: revision.endLine,
        original: revision.original,
        hash: revision.hash,
      });
    }
    forget();
    setRevision(null);
    setEdit(null);
    setLeaving(null);
    setReloaded(null);
    setReloadProblem(null);
    start.reset();
    cancel.reset();
    write.reset();
  }

  function finish() {
    // an answer is read: what the browser kept for it goes, a run still going stays
    if (shown !== undefined && shown.state !== 'running') forget();
    onClose();
  }

  // a run that ended first has its result shown instead, unless the person wants it gone
  function stop(done: () => void, whenEnded: boolean) {
    if (revision === null) return;
    cancel.mutate(revision.runId, {
      onSuccess: done,
      onError: (error) => {
        if (whenEnded && isOver(error)) done();
      },
    });
  }

  function generate() {
    start.mutate(
      {
        projectId,
        boardId,
        path: basis.path,
        startLine: basis.startLine,
        endLine: basis.endLine,
        instruction: instruction.trim(),
        expectedHash: basis.hash,
      },
      {
        onSuccess: ({ started }) => {
          setRevision(started);
        },
      },
    );
  }

  // another tab or visit already revises on this board: follow that run
  function openRunning() {
    const other = storedRevision(boardId);
    if (other === null) return;
    setRevision(other);
    setBasis({ ...other });
    start.reset();
  }

  function apply() {
    if (shown?.state !== 'ready' || revision === null || pending || conflict) return;
    if (!hasChange(lineDiff(revision.original, text))) return;
    write.mutate(
      {
        projectId,
        boardId,
        path: revision.path,
        startLine: revision.startLine,
        endLine: revision.endLine,
        content: text,
        expectedHash: revision.hash,
      },
      {
        onSuccess: () => {
          forgetRevision(boardId, revision.runId);
          onApplied(revision.path);
          onClose();
        },
      },
    );
  }

  function copy() {
    Promise.resolve()
      .then(() => navigator.clipboard.writeText(text))
      .then(
        () => {
          toast({ message: 'Text copied.' });
        },
        () => {
          toast({ message: 'Could not copy the text.', tone: 'danger' });
        },
      );
  }

  // reads the document again and aims the same lines at its new text, where they still are
  async function reload() {
    setReloading(true);
    setReloadProblem(null);
    setReloaded(null);
    try {
      const fresh = await reloadDocFile(client, projectId, boardId, lines.path);
      const found = findLines(fresh.content, lines.original);
      const [at] = found;
      if (at === undefined || found.length > 1) {
        setReloadProblem(at === undefined ? GONE_MESSAGE : MANY_MESSAGE);
        return;
      }
      if (revision === null) {
        setBasis({ ...basis, ...at, hash: fresh.hash });
        start.reset();
      } else {
        const next = { ...revision, ...at, hash: fresh.hash };
        keepRevision(boardId, next);
        setRevision(next);
        write.reset();
      }
      setReloaded(
        `The document was read again. These are now lines ${String(at.startLine)} to ${String(at.endLine)}.`,
      );
    } catch (error) {
      setReloadProblem(problemMessage(error, {}, 'Could not reload the document.'));
    } finally {
      setReloading(false);
    }
  }

  function conflictChoice(withCopy: boolean) {
    if (!conflict) return null;
    return (
      <ConflictChoice
        label="Save conflict"
        message={CHANGED}
        reloadLabel="Reload document"
        busy={pending || reloading}
        loaded
        autoFocus
        onReload={() => {
          void reload();
        }}
        extra={
          withCopy ? (
            <Button type="button" className="small" onClick={copy}>
              Copy text
            </Button>
          ) : undefined
        }
      />
    );
  }

  // the first action to leave: a question where something would be lost
  function leave() {
    if (shown?.state === 'running') setLeaving('running');
    else if (edited || typed) setLeaving('close');
    else finish();
  }

  function discardPrompt(onDiscard: () => void) {
    return (
      <DiscardPrompt
        onDiscard={onDiscard}
        onKeep={() => {
          setLeaving(null);
        }}
      />
    );
  }

  function submit(event: SubmitEvent<HTMLFormElement>) {
    event.preventDefault();
    if (pending || leaving !== null || reloading) return;
    if (active === null) {
      const length = instructionLength(instruction);
      if (length > 0 && length <= INSTRUCTION_MAX && !conflict) generate();
    } else if (shown?.state === 'ready') {
      apply();
    }
  }

  function body() {
    if (active === null) {
      const running = isRunning(start.error) && storedRevision(boardId) !== null;
      return (
        <InstructionStep
          original={lines.original}
          instruction={instruction}
          onInstruction={setInstruction}
          pending={start.isPending || reloading}
          problem={reloadProblem ?? startProblem(start.error)}
          fieldProblem={instructionProblem(start.error)}
          conflict={conflictChoice(false)}
          note={reloaded}
          running={
            running ? (
              <div className="actions">
                <Button type="button" className="small" onClick={openRunning}>
                  Open the running revision
                </Button>
              </div>
            ) : null
          }
          prompt={leaving === 'close' ? discardPrompt(finish) : null}
          onCancel={() => {
            if (typed) setLeaving('close');
            else finish();
          }}
        />
      );
    }
    if (shown === undefined) {
      if (query.isError) {
        return (
          <LoadFailedStep
            onRetry={() => {
              void query.refetch();
            }}
            onClose={finish}
          />
        );
      }
      return <LoadingStep onClose={finish} />;
    }
    switch (shown.state) {
      case 'running':
        return (
          <WaitingStep
            since={active.startedAt}
            kept={keptRevision?.runId === active.runId}
            pending={cancel.isPending}
            problem={cancelProblem(cancel.error)}
            prompt={
              leaving === 'running' ? (
                <RunningPrompt
                  pending={cancel.isPending}
                  onStop={() => {
                    stop(() => {
                      forget();
                      onClose();
                    }, true);
                  }}
                  onKeep={onClose}
                />
              ) : null
            }
            onCancel={() => {
              stop(toInstruction, false);
            }}
            onClose={leave}
          />
        );
      case 'failed':
        return (
          <FailedStep
            message={shown.failure?.message ?? 'The run failed.'}
            onRetry={toInstruction}
            onClose={finish}
          />
        );
      case 'ready':
        return (
          <ReviewStep
            original={active.original}
            proposal={text}
            onProposal={(next) => {
              setEdit({ runId: shown.runId, text: next });
            }}
            conflict={conflictChoice(true)}
            pending={write.isPending}
            problem={reloadProblem ?? applyProblem(write.error)}
            canApply={!conflict && !reloading && hasChange(lineDiff(active.original, text))}
            note={reloaded}
            prompt={
              leaving === null
                ? null
                : discardPrompt(() => {
                    if (leaving === 'again') toInstruction();
                    else finish();
                  })
            }
            onAskAgain={() => {
              if (edited) setLeaving('again');
              else toInstruction();
            }}
            onClose={leave}
          />
        );
      case 'cancelled':
        return null;
    }
  }

  return (
    <Dialog
      labelledBy={titleId}
      describedBy={hintId}
      className="panel db-modal revise-dialog"
      onSubmit={submit}
      onEscape={() => {
        if (pending) return;
        if (leaving !== null) setLeaving(null);
        else leave();
      }}
      onBackdrop={() => {
        if (shown?.state === 'running') setLeaving('running');
        else finish();
      }}
      backdropDirty={edited || typed}
      backdropPending={pending}
    >
      <header className="revise-head">
        <h2 id={titleId}>Change with Claude</h2>
        <p id={hintId} className="muted revise-where">
          <span className="mono">{lines.path}</span>, lines {String(lines.startLine)} to{' '}
          {String(lines.endLine)}
        </p>
      </header>
      {body()}
    </Dialog>
  );
}
