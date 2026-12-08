import { ApiProblemError } from '../../shared/api/errors';
import { problemMessage, type ProblemMessages } from '../../shared/api/problemMessage';

export const BOARD_NAME_MAX_LENGTH = 200;

export const BOARD_CONFLICT_MESSAGE =
  'This board changed in the meantime. It is up to date now; check it and try again.';
export const BOARD_GONE_MESSAGE = 'This board no longer exists.';

const COMMON: ProblemMessages = {
  'version-conflict': BOARD_CONFLICT_MESSAGE,
  'board-not-found': BOARD_GONE_MESSAGE,
  'project-not-found': 'This project no longer exists. The list is up to date now.',
  'runner-unreachable': 'This machine is not connected to the daemon. Try again in a moment.',
  'runner-not-found': 'The daemon does not know this machine any more. Reload the page.',
  'decision-needs-person': 'Only a person can do this, not an agent.',
};

// Refusals of one field of the new board or project; the rest show for the whole form.
const NAME_MESSAGES: ProblemMessages = {
  'board-name-empty': 'The name must not be empty.',
  'value-too-long': `The name has at most ${String(BOARD_NAME_MAX_LENGTH)} characters.`,
};
const PROJECT_KEY_MESSAGES: ProblemMessages = {
  'project-key-invalid': 'A key has 2 to 6 characters: a letter first, then letters or digits.',
  'project-exists': 'A project with this key exists already.',
};
const PROJECT_NAME_MESSAGES: ProblemMessages = {
  'project-name-empty': 'The project name must not be empty.',
};

function fieldMessage(error: unknown, messages: ProblemMessages): string | null {
  if (!(error instanceof ApiProblemError)) return null;
  return messages[error.code] ?? null;
}

export function boardNameProblem(error: unknown): string | null {
  return fieldMessage(error, NAME_MESSAGES);
}

export function projectKeyProblem(error: unknown): string | null {
  return fieldMessage(error, PROJECT_KEY_MESSAGES);
}

export function projectNameProblem(error: unknown): string | null {
  return fieldMessage(error, PROJECT_NAME_MESSAGES);
}

function formProblem(error: unknown, fallback: string): string | null {
  const named = [NAME_MESSAGES, PROJECT_KEY_MESSAGES, PROJECT_NAME_MESSAGES];
  if (named.some((messages) => fieldMessage(error, messages) !== null)) return null;
  return problemMessage(error, COMMON, fallback);
}

export function createBoardProblem(error: unknown): string | null {
  return formProblem(error, 'Could not create the board.');
}

export function renameBoardProblem(error: unknown): string | null {
  return formProblem(error, 'Could not rename the board.');
}

export function deleteBoardProblem(error: unknown): string | null {
  return formProblem(error, 'Could not delete the board.');
}

export function projectFormProblem(error: unknown): string | null {
  return formProblem(error, 'Could not create the project.');
}

export function repositoryProblem(error: unknown): string | null {
  return problemMessage(error, COMMON, 'Could not change the repository.');
}

export function fetchTicketsProblem(error: unknown): string | null {
  return problemMessage(error, COMMON, 'Could not fetch the tickets.');
}

export function createBranchProblem(error: unknown): string | null {
  return problemMessage(error, COMMON, 'Could not create the branch.');
}

export function ticketCount(count: number): string {
  return `${String(count)} ${count === 1 ? 'ticket' : 'tickets'}`;
}
