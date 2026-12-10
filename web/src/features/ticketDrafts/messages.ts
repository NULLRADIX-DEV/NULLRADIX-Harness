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

export function cancelProblem(error: unknown): string | null {
  // the run ended first; the dialog shows how
  if (error instanceof ApiProblemError && error.code === 'run-finished') return null;
  return problemMessage(error, COMMON, 'Could not cancel the draft. Try again.');
}

// What an accept refused: the first message of each field, by 0-based draft position.
export type RowProblems = ReadonlyMap<number, ReadonlyMap<string, string>>;

export function rowProblems(error: unknown): RowProblems {
  const found = new Map<number, Map<string, string>>();
  if (!(error instanceof ApiProblemError)) return found;
  for (const issue of error.fields) {
    const at = draftFieldOf(issue.field);
    if (at === null) continue;
    const fields = found.get(at.index) ?? new Map<string, string>();
    if (!fields.has(at.name)) fields.set(at.name, issue.message);
    found.set(at.index, fields);
  }
  return found;
}

export function acceptProblem(error: unknown): string | null {
  if (error instanceof ApiProblemError) {
    const [first] = rowProblems(error).keys();
    if (error.code === 'ticket-duplicate' && first !== undefined && error.existing !== null) {
      return `An open ticket already has the title of draft #${String(first + 1)}.`;
    }
    if (error.code === 'ticket-draft-invalid' && first !== undefined) {
      return 'Some drafts are not valid. The marked drafts say why.';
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
