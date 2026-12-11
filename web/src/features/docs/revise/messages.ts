import { ApiProblemError } from '../../../shared/api/errors';
import { problemMessage, type ProblemMessages } from '../../../shared/api/problemMessage';
import { isDocChanged } from '../queries';

export const INSTRUCTION_MAX = 4000;
export const RUNNING_MESSAGE = 'A revision is already running for this board.';
export const MANY_MESSAGE = 'These lines are in the document more than once; select them again.';
export const GONE_MESSAGE =
  'Those lines are not in the new text any more. Copy the text before closing.';

const COMMON: ProblemMessages = {
  'dispatch-no-account': 'No account is free. Add or free one in Settings > Accounts.',
  'doc-revision-running': RUNNING_MESSAGE,
  'doc-revision-not-found': 'This revision no longer exists. Ask Claude again.',
  'board-not-found': 'This board no longer exists.',
  'project-not-found': 'This project no longer exists.',
  'doc-not-found': 'This document is not there any more.',
  'decision-needs-person': 'Only a person can do this, not an agent.',
};

function codeOf(error: unknown): string | null {
  return error instanceof ApiProblemError ? error.code : null;
}

export function isRunning(error: unknown): boolean {
  return codeOf(error) === 'doc-revision-running';
}

// A cancel that came too late: the run ended or was never there.
export function isOver(error: unknown): boolean {
  return (
    error instanceof ApiProblemError && (error.code === 'run-finished' || error.status === 404)
  );
}

// The refusal of the instruction itself, shown under the field.
export function instructionProblem(error: unknown): string | null {
  if (!(error instanceof ApiProblemError) || error.code !== 'doc-revision-invalid') return null;
  return (
    error.fields.find((issue) => issue.field === 'instruction')?.message ??
    `The instruction has 1 to ${String(INSTRUCTION_MAX)} characters.`
  );
}

export function startProblem(error: unknown): string | null {
  if (instructionProblem(error) !== null || isDocChanged(error)) return null;
  return problemMessage(error, COMMON, 'Could not start the revision. Try again.');
}

export function cancelProblem(error: unknown): string | null {
  // the run ended first; the dialog shows how
  if (isOver(error)) return null;
  return problemMessage(error, COMMON, 'Could not cancel the revision. Try again.');
}

export function applyProblem(error: unknown): string | null {
  if (isDocChanged(error)) return null;
  return problemMessage(error, COMMON, 'Could not apply the proposal. Try again.');
}
