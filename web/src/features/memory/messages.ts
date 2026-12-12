import { problemMessage, type ProblemMessages } from '../../shared/api/problemMessage';

const MESSAGES: ProblemMessages = {
  'version-conflict': 'This entry changed in the meantime. It is up to date now; try again.',
  'memory-not-found': 'This entry no longer exists.',
  'memory-state-conflict': 'The state of this entry does not allow that. It is up to date now.',
  'decision-needs-person': 'Only a person decides about memory.',
  'memory-gap-not-found': 'That search is already gone.',
  'memory-version-not-found':
    'That version is gone: versions older than 90 days are dropped, except the newest 50.',
  'memory-version-scope-gone': 'The project or board of that version no longer exists.',
};

export function memoryProblem(error: unknown, fallback: string): string | null {
  return problemMessage(error, MESSAGES, fallback);
}
