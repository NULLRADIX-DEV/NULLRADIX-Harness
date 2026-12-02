import { ApiProblemError } from '../../shared/api/errors';
import { problemMessage, type ProblemMessages } from '../../shared/api/problemMessage';

const MESSAGES: ProblemMessages = {
  'version-conflict': 'This entry changed in the meantime. It is up to date now; try again.',
  'memory-not-found': 'This entry no longer exists.',
  'memory-state-conflict': 'The state of this entry does not allow that. It is up to date now.',
  'decision-needs-person': 'Only a person decides about memory.',
};

export function memoryProblem(error: unknown, fallback: string): string | null {
  return problemMessage(error, MESSAGES, fallback);
}

export function isConflict(error: unknown): boolean {
  return error instanceof ApiProblemError && error.code === 'version-conflict';
}
