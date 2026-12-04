import { ApiProblemError } from '../../shared/api/errors';
import { problemMessage, type ProblemMessages } from '../../shared/api/problemMessage';

const MESSAGES: ProblemMessages = {
  'version-conflict': 'This question changed in the meantime. It is up to date now; try again.',
  'question-state-invalid': 'This question is decided already. Reopen it first.',
  'decision-ambiguous': 'Choose an option or write an own answer, not both.',
  'decision-option-unknown': 'This option is not one of the newest round.',
  'decision-reason-missing': 'Discarding needs a reason.',
  'human-only': 'Only a person decides a question.',
  'autopilot-reason-reserved':
    'A reason starting with "Autopilot:" is kept for the dispatcher. Write it another way.',
  'comment-empty': 'A comment needs a text.',
  'title-empty': 'The question needs a title.',
  'question-not-found': 'This question no longer exists.',
  'question-not-open': 'Only open questions are researched.',
  'research-running': 'A research of this question is running already.',
  'board-repo-missing':
    'Link the question to a ticket of a board with a repository, or set the repository of a board of its project.',
  'dispatch-paused': 'The dispatcher is paused. Resume it or wait for the pause to end.',
  'dispatch-no-account': 'No Claude account is free right now. Try again when a limit resets.',
  'research-worktree-busy':
    'A folder of an earlier research is in the way. Check the folder next to the repository by hand.',
  'question-ticket-unknown': 'A ticket does not exist.',
  'question-ticket-other-project': 'A question is only about tickets of its own project.',
  'ticket-id-invalid': 'Write tickets as keys such as ARC-0007.',
  'reference-invalid': 'Write a question or ticket key such as ARC-Q0002 or ARC-0007.',
  'dependency-unknown': 'This question or ticket does not exist.',
  'dependency-self': 'A question cannot wait for itself.',
  'decision-needs-person': 'Only a person lets a ticket go from an open question.',
};

export function questionProblem(error: unknown, fallback: string): string | null {
  return problemMessage(error, MESSAGES, fallback);
}

// The input field the daemon named for a refusal, such as `title` or `dependsOn`.
export function problemField(error: unknown): string | null {
  return error instanceof ApiProblemError ? (error.fields[0]?.field ?? null) : null;
}

export function isConflict(error: unknown): boolean {
  return error instanceof ApiProblemError && error.code === 'version-conflict';
}
