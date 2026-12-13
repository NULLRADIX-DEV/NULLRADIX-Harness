import { problemMessage, type ProblemMessages } from '../../shared/api/problemMessage';

const MESSAGES: ProblemMessages = {
  'version-conflict': 'This entry changed in the meantime. It is up to date now; try again.',
  'memory-not-found': 'This entry no longer exists.',
  'memory-state-conflict': 'The state of this entry does not allow that. It is up to date now.',
  'decision-needs-person': 'Only a person decides about memory.',
  'memory-consolidation-running': 'A consolidation is running right now. Try again in a moment.',
  'memory-review-invalid': 'The review date must lie in the future.',
  'memory-gap-not-found': 'That search is already gone.',
  'memory-link-loop':
    'One of these entries already replaces the one that should stay, so they cannot be merged that way. Choose another entry to keep.',
  'memory-merge-scope':
    'The entry that stays does not apply everywhere the others do, so merging would lose knowledge. Lift to General instead, or keep a General entry.',
  'memory-duplicates-invalid':
    'That is not a group the daemon can act on: name 2 to 20 different entries.',
  'memory-version-not-found':
    'That version is gone: versions older than 90 days are dropped, except the newest 50.',
  'memory-version-scope-gone': 'The project or board of that version no longer exists.',
};

export function memoryProblem(error: unknown, fallback: string): string | null {
  return problemMessage(error, MESSAGES, fallback);
}
