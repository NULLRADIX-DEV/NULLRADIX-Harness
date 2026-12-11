import { ApiProblemError } from '../../shared/api/errors';
import { problemMessage, type ProblemMessages } from '../../shared/api/problemMessage';
import { ticketCount } from '../board/boardMessages';
import { TEXT_MAX, draftFieldOf } from './draftModel';

export const RUNNING_MESSAGE = 'A draft is already being written for this board.';
export const NO_ACCOUNT_MESSAGE = 'No account is free. Add or free one in Settings > Accounts.';
export const TEXT_MESSAGE = `The description has 1 to ${String(TEXT_MAX)} characters.`;
export const GONE_MESSAGE = 'This draft no longer exists. Write the tickets again.';

const COMMON: ProblemMessages = {
  'ticket-draft-running': RUNNING_MESSAGE,
  'dispatch-no-account': NO_ACCOUNT_MESSAGE,
  'ticket-draft-not-found': GONE_MESSAGE,
  'doc-not-found': 'This document no longer exists.',
  'doc-too-large': 'This document is too large to turn into tickets.',
  'board-not-found': 'This board no longer exists.',
  'project-not-found': 'This project no longer exists.',
  'decision-needs-person': 'Only a person can do this, not an agent.',
};

export function startProblem(error: unknown): string | null {
  if (error instanceof ApiProblemError && error.code === 'ticket-draft-text-invalid') return null;
  return problemMessage(error, COMMON, 'Could not start writing the tickets. Try again.');
}

// The refusal of the text itself, shown under the field.
export function textProblem(error: unknown): string | null {
  return error instanceof ApiProblemError && error.code === 'ticket-draft-text-invalid'
    ? TEXT_MESSAGE
    : null;
}

// Another draft of the board is still being written.
export function isBusy(error: unknown): boolean {
  return error instanceof ApiProblemError && error.code === 'ticket-draft-running';
}

// A cancel that came too late: the run ended or was never there.
export function isOver(error: unknown): boolean {
  return (
    error instanceof ApiProblemError && (error.code === 'run-finished' || error.status === 404)
  );
}

export function cancelProblem(error: unknown): string | null {
  // the run ended first; the dialog shows how
  if (error instanceof ApiProblemError && error.code === 'run-finished') return null;
  return problemMessage(error, COMMON, 'Could not cancel the draft. Try again.');
}

// What an accept refused: the first message of each field, by draft id, which outlives edits.
export type RowProblems = ReadonlyMap<number, ReadonlyMap<string, string>>;

// `sent` holds the id of each draft in the order of the request.
export function rowProblems(error: unknown, sent: readonly number[]): RowProblems {
  const found = new Map<number, Map<string, string>>();
  if (!(error instanceof ApiProblemError)) return found;
  for (const issue of error.fields) {
    const at = draftFieldOf(issue.field);
    const id = at === null ? undefined : sent[at.index];
    if (at === null || id === undefined) continue;
    const fields = found.get(id) ?? new Map<string, string>();
    if (!fields.has(at.name)) fields.set(at.name, issue.message);
    found.set(id, fields);
  }
  return found;
}

// `at` is the position of the first refused draft that is still there, null once all are gone.
export function acceptProblem(
  error: unknown,
  refused: RowProblems,
  at: number | null,
): string | null {
  if (error instanceof ApiProblemError && refused.size > 0) {
    const duplicate = error.code === 'ticket-duplicate' && error.existing !== null;
    if (duplicate || error.code === 'ticket-draft-invalid') {
      // the drafts it was about are gone
      if (at === null) return null;
      return duplicate
        ? `An open ticket already has the title of draft #${String(at + 1)}.`
        : 'Some drafts are not valid. The marked drafts say why.';
    }
  }
  return problemMessage(error, COMMON, 'Could not create the tickets. Try again.');
}

export function createdMessage(keys: readonly string[]): string {
  return `Created ${ticketCount(keys.length)}: ${keys.join(', ')}`;
}

export function leftOutTitle(count: number): string {
  return count === 1 ? '1 suggestion was left out' : `${String(count)} suggestions were left out`;
}
