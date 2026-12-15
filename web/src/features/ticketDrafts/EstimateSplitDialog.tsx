import { useId, useState, type SubmitEvent } from 'react';
import { ApiProblemError } from '../../shared/api/errors';
import { Dialog } from '../../shared/ui/Dialog';
import { useToast } from '../../shared/ui/Toast';
import type { Board } from '../boards/queries';
import { ticketCount } from '../board/boardMessages';
import { ESTIMATE_MESSAGES } from '../estimates/messages';
import { useSplitEstimate, type Estimate } from '../estimates/queries';
import { ReviewStep, type Leaving } from './DraftReview';
import { inputOf, type DraftRow } from './draftModel';
import { acceptProblem, rowProblems, type RowProblems } from './messages';
import './ticketDrafts.css';

const PARTS_MIN = 2;
const PARTS_MAX = 8;
const PARTS_MESSAGE = `A split makes ${String(PARTS_MIN)} to ${String(PARTS_MAX)} tickets.`;

const NO_REFUSAL: RowProblems = new Map();

// The parts the model suggested, as rows to review.
function splitRows(parts: Estimate['split']): DraftRow[] {
  return parts.map((part, id) => ({
    id,
    title: part.title,
    description: part.description,
    acceptance: part.acceptance,
    steps: [],
    labels: [],
    dependsOn: [],
  }));
}

// The refusals only a split knows get their own text; the others read as an accept of drafts.
function splitProblem(error: unknown, refused: RowProblems, at: number | null): string | null {
  if (error instanceof ApiProblemError && refused.size === 0) {
    const known = ESTIMATE_MESSAGES[error.code];
    if (known !== undefined) return known;
  }
  return acceptProblem(error, refused, at);
}

function sameRows(rows: readonly DraftRow[], first: readonly DraftRow[]): boolean {
  const sent = (list: readonly DraftRow[]) => JSON.stringify(list.map(inputOf));
  return sent(rows) === sent(first);
}

// The suggested split of an estimate in the review of the ticket drafts; Create splits the ticket.
export function EstimateSplitDialog({
  ticketKey,
  estimate,
  board,
  onClose,
}: {
  ticketKey: string;
  estimate: Estimate;
  board: Board;
  onClose: () => void;
}) {
  const titleId = useId();
  const toast = useToast();
  const split = useSplitEstimate();
  // the rows and the version they come from stay together
  const [first] = useState(() => splitRows(estimate.split));
  const [version] = useState(estimate.version);
  const [rows, setRows] = useState<DraftRow[]>(first);
  const [leaving, setLeaving] = useState<Leaving | null>(null);
  const [refused, setRefused] = useState<RowProblems>(NO_REFUSAL);
  const [count, setCount] = useState<string | null>(null);
  const edited = !sameRows(rows, first);
  const pending = split.isPending;
  const refusedAt = rows.findIndex((row) => refused.has(row.id));
  const problem = count ?? splitProblem(split.error, refused, refusedAt < 0 ? null : refusedAt);

  function close() {
    if (pending) return;
    if (edited) setLeaving('close');
    else onClose();
  }

  function create() {
    if (rows.length < PARTS_MIN || rows.length > PARTS_MAX) {
      setCount(PARTS_MESSAGE);
      return;
    }
    setCount(null);
    const sent = rows.map((row) => row.id);
    setRefused(NO_REFUSAL);
    split.mutate(
      { ticketKey, version, drafts: rows.map(inputOf) },
      {
        onSuccess: (created) => {
          const keys = created.map((ticket) => ticket.key);
          toast({
            message: `Split ${ticketKey} into ${ticketCount(keys.length)}: ${keys.join(', ')}`,
            tone: 'success',
          });
          onClose();
        },
        onError: (error) => {
          setRefused(rowProblems(error, sent));
        },
      },
    );
  }

  function submit(event: SubmitEvent<HTMLFormElement>) {
    event.preventDefault();
    if (!pending && leaving === null) create();
  }

  return (
    <Dialog
      labelledBy={titleId}
      className="panel db-modal draft-dialog is-review"
      onSubmit={submit}
      onEscape={() => {
        if (pending) return;
        if (leaving !== null) setLeaving(null);
        else close();
      }}
      onBackdrop={close}
      backdropDirty={edited}
      backdropPending={pending}
    >
      <h2 id={titleId}>Split {ticketKey}</h2>
      <ReviewStep
        board={board}
        rows={rows}
        onRows={(next) => {
          setRows(next);
          setCount(null);
        }}
        dropped={[]}
        problem={problem}
        refused={refused}
        pending={pending}
        leaving={leaving}
        createLabel={(parts) => `Split into ${ticketCount(parts)}`}
        onDiscard={close}
        onLeave={onClose}
        onKeep={() => {
          setLeaving(null);
        }}
      />
    </Dialog>
  );
}
