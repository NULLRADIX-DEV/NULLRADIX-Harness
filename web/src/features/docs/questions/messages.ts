import { ApiProblemError } from '../../../shared/api/errors';
import { problemMessage, type ProblemMessages } from '../../../shared/api/problemMessage';
import { questionProblem } from '../../questions/messages';

export const RUNNING_MESSAGE = 'Questions are already being searched for this board.';
export const NO_ACCOUNT_MESSAGE = 'No account is free. Add or free one in Settings > Accounts.';
export const GONE_MESSAGE = 'This search no longer exists. Search the document again.';
export const TICKETS_MESSAGE = 'Could not read the tickets of this document. Try again.';
export const TITLE_MISSING = 'Give the question a title.';

const COMMON: ProblemMessages = {
  'question-draft-running': RUNNING_MESSAGE,
  'dispatch-no-account': NO_ACCOUNT_MESSAGE,
  'question-draft-not-found': GONE_MESSAGE,
  'doc-not-found': 'This document no longer exists.',
  'doc-too-large': 'This document is too large to search.',
  'doc-path-too-long': 'The path of this document is too long to search it.',
  'board-not-found': 'This board no longer exists.',
  'project-not-found': 'This project no longer exists.',
  'decision-needs-person': 'Only a person can do this, not an agent.',
};

export function questionCount(count: number): string {
  return `${String(count)} ${count === 1 ? 'question' : 'questions'}`;
}

export function startProblem(error: unknown): string | null {
  return problemMessage(error, COMMON, 'Could not start the search. Try again.');
}

// Another search of the board is still running.
export function isBusy(error: unknown): boolean {
  return error instanceof ApiProblemError && error.code === 'question-draft-running';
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
  return problemMessage(error, COMMON, 'Could not cancel the search. Try again.');
}

// What one refused question has to say: a message per field, and one for the whole draft.
export interface RowProblem {
  fields: ReadonlyMap<string, string>;
  message: string | null;
}

const FIELDS = new Set(['title', 'description']);

// Messages of the title and the description go to those fields, anything else to the draft.
export function rowProblem(error: unknown): RowProblem {
  const fields = new Map<string, string>();
  const rest: string[] = [];
  if (error instanceof ApiProblemError) {
    for (const issue of error.fields) {
      if (FIELDS.has(issue.field)) {
        if (!fields.has(issue.field)) fields.set(issue.field, issue.message);
      } else {
        rest.push(issue.message);
      }
    }
    if (fields.size > 0 && rest.length === 0) return { fields, message: null };
  }
  return { fields, message: questionProblem(error, 'Could not create the question. Try again.') };
}

export function answerProblem(error: unknown): string {
  return questionProblem(error, 'Could not answer the question.') ?? 'Could not answer it.';
}

export function createdMessage(keys: readonly string[]): string {
  return `Created ${questionCount(keys.length)}: ${keys.join(', ')}`;
}
