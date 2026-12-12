import { useQuery, useQueryClient } from '@tanstack/react-query';
import { useEffect, useEffectEvent, useId, useState, type SubmitEvent } from 'react';
import { problemMessage } from '../../../shared/api/problemMessage';
import { Dialog } from '../../../shared/ui/Dialog';
import { useToast } from '../../../shared/ui/Toast';
import { useAnswerQuestion, useCreateQuestion } from '../../questions/queries';
import type { Board } from '../../boards/queries';
import {
  FailedStep,
  LoadFailedStep,
  LoadingStep,
  StartingStep,
  WaitingStep,
} from '../../ticketDrafts/DraftSteps';
import type { DraftDocument } from '../../ticketDrafts/draftStore';
import { docTicketsQuery, type DocTicket } from '../progress/queries';
import {
  canCreate,
  createInOrder,
  rowsOf,
  type CreatedResult,
  type FailedResult,
  type QuestionRow,
  type RowResult,
} from './create';
import {
  GONE_MESSAGE,
  RUNNING_MESSAGE,
  TICKETS_MESSAGE,
  answerProblem,
  cancelProblem,
  createdMessage,
  isBusy,
  rowProblem,
  startProblem,
  type RowProblem,
} from './messages';
import { QuestionReview, type MadeQuestion } from './QuestionReview';
import { BusyStep } from './QuestionSteps';
import {
  forgetQuestionRun,
  markQuestionsDone,
  storedQuestionRun,
  useStoredQuestionRun,
  type StoredQuestionRun,
} from './questionStore';
import {
  isGone,
  questionDraftQuery,
  useCancelQuestionDraft,
  useStartQuestionDrafts,
} from './queries';

const NO_PROBLEMS: ReadonlyMap<number, RowProblem> = new Map();
const NO_FIXED: ReadonlySet<string> = new Set();

// What is left to say about the drafts that are still there: refused fields not edited since.
function problemsOf(
  refused: ReadonlyMap<number, RowProblem>,
  fixed: ReadonlySet<string>,
  rows: readonly QuestionRow[],
): ReadonlyMap<number, RowProblem> {
  const left = new Map<number, RowProblem>();
  for (const [id, problem] of refused) {
    if (!rows.some((row) => row.id === id)) continue;
    const fields = new Map(
      [...problem.fields].filter(([name]) => !fixed.has(`${String(id)}:${name}`)),
    );
    if (fields.size > 0 || problem.message !== null)
      left.set(id, { fields, message: problem.message });
  }
  return left;
}

interface Edit {
  runId: string;
  rows: QuestionRow[];
}

// Claude lists the open questions of a document; nothing is created before Create.
export function QuestionDraftDialog({
  board,
  document,
  resume = false,
  onClose,
}: {
  board: Board;
  document: DraftDocument;
  // show the run this browser kept for the board instead of starting one
  resume?: boolean;
  onClose: () => void;
}) {
  const titleId = useId();
  const toast = useToast();
  const client = useQueryClient();
  const [runId, setRunId] = useState<string | null>(() =>
    resume ? (storedQuestionRun(board.id)?.runId ?? null) : null,
  );
  // the document of the run on show
  const [from, setFrom] = useState<DraftDocument>(document);
  const [startedAt] = useState(() => Date.now());
  const [edit, setEdit] = useState<Edit | null>(null);
  const [leaving, setLeaving] = useState(false);
  // what the last Create refused, and the fields edited since, as `id:field`
  const [refused, setRefused] = useState<ReadonlyMap<number, RowProblem>>(NO_PROBLEMS);
  const [fixed, setFixed] = useState<ReadonlySet<string>>(NO_FIXED);
  const [made, setMade] = useState<MadeQuestion[]>([]);
  const [formProblem, setFormProblem] = useState<string | null>(null);
  const [creating, setCreating] = useState(false);
  const kept = useStoredQuestionRun(board.id);
  const start = useStartQuestionDrafts();
  const cancel = useCancelQuestionDraft();
  const createQuestion = useCreateQuestion();
  const answerQuestion = useAnswerQuestion();
  const query = useQuery({ ...questionDraftQuery(runId ?? ''), enabled: runId !== null });
  const run = runId === null ? undefined : query.data;
  // a run of another board or one that is gone or cancelled has nothing to show
  const stale =
    runId !== null && (isGone(query.error, run) || (run !== undefined && run.boardId !== board.id));
  const active = stale ? null : runId;
  const shown = stale ? undefined : run;
  const since = kept?.runId === active ? kept.startedAt : startedAt;

  useEffect(() => {
    if (stale) forgetQuestionRun(board.id, runId);
  }, [stale, runId, board.id]);

  const begin = useEffectEvent(() => {
    generate();
  });
  // only the first start is automatic; Try again starts the next
  useEffect(() => {
    if (!resume) begin();
  }, [resume]);

  if (shown?.state === 'ready' && edit?.runId !== shown.runId) {
    setEdit({ runId: shown.runId, rows: rowsOf(shown.drafts, doneOf(shown.runId), shown.path) });
  }
  const ready = shown?.state === 'ready' && edit?.runId === shown.runId ? edit.rows : [];
  // a draft another tab of this run made leaves the list
  const gone = shown !== undefined && kept?.runId === shown.runId ? kept.done : [];
  const rows = ready.some((row) => gone.includes(row.id))
    ? ready.filter((row) => !gone.includes(row.id))
    : ready;
  const pending = start.isPending || cancel.isPending || creating;
  // the question belongs to the review: a run that went away takes it along
  if (leaving && (shown?.state !== 'ready' || rows.length === 0)) setLeaving(false);
  const problems = problemsOf(refused, fixed, rows);
  // another start's refusal names the run this browser kept
  const other = isBusy(start.error) ? storedQuestionRun(board.id) : null;

  // the drafts of a run that already became questions, as the browser keeps them
  function doneOf(id: string): number[] {
    const stored = storedQuestionRun(board.id);
    return stored?.runId === id ? stored.done : [];
  }

  function forget() {
    if (runId !== null) forgetQuestionRun(board.id, runId);
  }

  // an answer is read: what the browser kept for it goes, a run still going stays
  function finish() {
    if (shown !== undefined && shown.state !== 'running') forget();
    onClose();
  }

  function leave() {
    if (shown?.state === 'ready' && rows.length > 0) setLeaving(true);
    else finish();
  }

  function again() {
    forget();
    setRunId(null);
    setEdit(null);
    setLeaving(false);
    setRefused(NO_PROBLEMS);
    setFixed(NO_FIXED);
    setMade([]);
    setFormProblem(null);
    start.reset();
    cancel.reset();
    generate();
  }

  // a run that ended first has its result shown instead, unless the person wants it gone
  function stop(done: () => void) {
    if (runId === null) return;
    cancel.mutate(runId, { onSuccess: done });
  }

  function follow(run: StoredQuestionRun) {
    setRunId(run.runId);
    setFrom({ path: run.path, title: run.title });
    // the refusal is answered: it must not show again
    start.reset();
  }

  function generate() {
    start.mutate(
      { projectId: board.projectId, boardId: board.id, path: from.path, title: from.title },
      {
        onSuccess: (started) => {
          setRunId(started.runId);
        },
      },
    );
  }

  async function create() {
    if (shown?.state !== 'ready' || !canCreate(rows) || creating) return;
    const { runId: id, path } = shown;
    setCreating(true);
    setFormProblem(null);
    setRefused(NO_PROBLEMS);
    setFixed(NO_FIXED);
    try {
      const tickets = await readTickets(path);
      if (tickets === null) return;
      const results = await createInOrder(rows, path, tickets, {
        create: async (body) => {
          const { question } = await createQuestion.mutateAsync({
            projectId: board.projectId,
            input: body,
          });
          return { key: question.key, version: question.version };
        },
        answer: (key, version, text) => answerQuestion.mutateAsync({ key, version, text }),
        onCreated: (row) => {
          markQuestionsDone(board.id, id, [row.id]);
        },
        isDone: (row) => doneOf(id).includes(row.id),
      });
      settle(id, results);
    } finally {
      setCreating(false);
    }
  }

  // the questions hold the tickets of their heading, so those are read fresh
  async function readTickets(path: string): Promise<readonly DocTicket[] | null> {
    try {
      const found = await client.query({
        ...docTicketsQuery(board.projectId, board.id, path),
        staleTime: 0,
      });
      return found.items;
    } catch (error) {
      setFormProblem(problemMessage(error, {}, TICKETS_MESSAGE));
      return null;
    }
  }

  // made questions leave the list, refused drafts stay with what was said
  function settle(id: string, results: readonly RowResult[]) {
    const done = results.filter((result): result is CreatedResult => result.kind === 'created');
    const failed = results.filter((result): result is FailedResult => result.kind === 'failed');
    const nowMade = [
      ...made,
      ...done.map((result) => ({
        key: result.key,
        title: result.row.title.trim(),
        answered: result.answered,
        answerProblem: result.answerError === null ? null : answerProblem(result.answerError),
      })),
    ];
    const madeIds = new Set(done.map((result) => result.row.id));
    // drafts another tab made meanwhile are not offered either
    const others = doneOf(id);
    const left = rows.filter((row) => !madeIds.has(row.id) && !others.includes(row.id));
    setMade(nowMade);
    setEdit({ runId: id, rows: left });
    setRefused(new Map(failed.map((result) => [result.row.id, rowProblem(result.error)])));
    if (left.length > 0) return;
    // nothing is left to offer again after a reload
    forgetQuestionRun(board.id, id);
    if (nowMade.every((one) => one.answerProblem === null)) {
      toast({ message: createdMessage(nowMade.map((one) => one.key)), tone: 'success' });
      onClose();
    }
  }

  function changeRows(next: QuestionRow[], changed: { id: number; field: string } | null) {
    if (shown?.state !== 'ready') return;
    setEdit({ runId: shown.runId, rows: next });
    // a message about a field that was edited since is out of date
    if (changed !== null) setFixed(new Set([...fixed, `${String(changed.id)}:${changed.field}`]));
  }

  function submit(event: SubmitEvent<HTMLFormElement>) {
    event.preventDefault();
    if (pending || leaving) return;
    if (shown?.state === 'ready') void create();
  }

  function body() {
    if (active === null) {
      if (isBusy(start.error)) {
        if (other !== null) {
          return (
            <BusyStep
              title={other.title}
              onOpen={() => {
                follow(other);
              }}
              onClose={onClose}
            />
          );
        }
        return (
          <FailedStep
            summary="No search was started."
            message={RUNNING_MESSAGE}
            onRetry={generate}
            onClose={onClose}
          />
        );
      }
      if (start.isError) {
        return (
          <FailedStep
            summary="No search was started."
            message={startProblem(start.error) ?? GONE_MESSAGE}
            onRetry={generate}
            onClose={onClose}
          />
        );
      }
      // a resumed run that is gone has nothing to show; a new start is not made unasked
      if (resume && start.isIdle) {
        return (
          <FailedStep
            summary="No search was found."
            message={GONE_MESSAGE}
            onRetry={generate}
            onClose={onClose}
          />
        );
      }
      return <StartingStep title={document.title} onClose={onClose} />;
    }
    if (shown === undefined) {
      if (query.isError) {
        return (
          <LoadFailedStep
            title="Open questions"
            onRetry={() => {
              void query.refetch();
            }}
            onClose={onClose}
          />
        );
      }
      return <LoadingStep onClose={onClose} />;
    }
    switch (shown.state) {
      case 'running':
        return (
          <WaitingStep
            heading="Looking for open questions..."
            since={since}
            fromDocument
            pending={cancel.isPending}
            problem={cancelProblem(cancel.error)}
            onCancel={() => {
              // a run that ended meanwhile shows its result
              stop(() => {
                forget();
                onClose();
              });
            }}
            onDiscard={() => undefined}
          />
        );
      case 'failed':
        return (
          <FailedStep
            summary="No questions were found."
            message={shown.failure?.message ?? 'The run failed.'}
            onRetry={again}
            onClose={() => {
              forget();
              onClose();
            }}
          />
        );
      case 'ready':
        return (
          <QuestionReview
            path={shown.path}
            rows={rows}
            onRows={changeRows}
            dropped={shown.dropped}
            refusal={refused}
            problems={problems}
            made={made}
            found={shown.drafts.length}
            problem={formProblem}
            pending={creating}
            leaving={leaving}
            onClose={leave}
            onLeave={finish}
            onKeep={() => {
              setLeaving(false);
            }}
          />
        );
      case 'cancelled':
        return null;
    }
  }

  return (
    <Dialog
      labelledBy={titleId}
      className={
        shown?.state === 'ready'
          ? 'panel db-modal draft-dialog is-review'
          : 'panel db-modal draft-dialog'
      }
      onSubmit={submit}
      onEscape={() => {
        if (pending) return;
        if (leaving) setLeaving(false);
        else leave();
      }}
      onBackdrop={() => {
        if (!pending) leave();
      }}
      backdropDirty={rows.length > 0}
      backdropPending={pending}
    >
      <h2 id={titleId}>{`Open questions in ${from.title}`}</h2>
      {body()}
    </Dialog>
  );
}
