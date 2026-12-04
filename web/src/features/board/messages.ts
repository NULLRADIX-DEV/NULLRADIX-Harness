import { ApiProblemError } from '../../shared/api/errors';
import { problemMessage, type ProblemMessages } from '../../shared/api/problemMessage';
import type { Ticket } from '../tickets/queries';

export const ACCEPTANCE_QUESTION = 'How can one tell it is finished?';
export const CONFLICT_MESSAGE =
  'This ticket changed in the meantime. It is up to date now; check it and try again.';
export const STEP_CONFLICT_MESSAGE =
  'This step changed in the meantime. The steps are up to date now.';
export const GONE_MESSAGE = 'This ticket no longer exists.';
export const DEPENDENCY_OPEN_MESSAGE =
  'An open dependency holds this ticket back; finish it first.';

// The saved value of a field changed while the user typed over it.
export class FieldConflict {
  readonly label: string;

  constructor(label: string) {
    this.label = label;
  }
}

// Refusals of a planning, by the Plan button and by a move into In planning.
export const PLANNING_MESSAGES: ProblemMessages = {
  'plan-not-possible':
    'This ticket cannot be planned now: it is being worked on, done or not needed, or another run of it is under way.',
  'plan-waiting-question': 'An open question holds this ticket back; decide it first.',
  'plan-running': 'A planning of this ticket is running already.',
  'plan-claimed': 'Another agent is planning this ticket right now.',
  'plan-no-repo':
    'Set the repository of the board of this ticket on this machine, then plan it again.',
  'dispatch-paused': 'The dispatcher is paused. Resume it or wait for the pause to end.',
  'dispatch-no-account': 'No Claude account is free right now. Try again when a limit resets.',
  'plan-worktree-busy':
    'A folder of an earlier planning is in the way. Check the folder next to the repository by hand.',
  'ticket-not-found': 'This ticket no longer exists.',
};

// A start the daemon could not carry out; its detail says why.
const START_FAILED = new Set(['work-start-failed', 'runner-failed']);

// Refusals of a work start; the daemon's detail says why.
const WORK_REFUSED = new Set(['work-not-ready', 'work-folder-busy', 'work-start-conflict']);

// Other refusals of a run start show the reason in their detail.
const TICKET_MESSAGES: ProblemMessages = {
  ...PLANNING_MESSAGES,
  'version-conflict': CONFLICT_MESSAGE,
  'step-changed': STEP_CONFLICT_MESSAGE,
  'ticket-not-found': GONE_MESSAGE,
  'step-not-found': 'This step no longer exists. The steps are up to date now.',
  'acceptance-missing': `Done needs acceptance criteria. ${ACCEPTANCE_QUESTION}`,
  'not-needed-human-only': 'Only a person can mark a ticket as not needed.',
  'question-open': 'An open question holds this ticket back; decide it first.',
  'dependency-open': DEPENDENCY_OPEN_MESSAGE,
  'dependency-self': 'A ticket cannot depend on itself.',
  'dependency-unknown': 'That dependency does not exist.',
  'nothing-changed': 'Nothing changed.',
  'title-empty': 'The title must not be empty.',
  'step-empty': 'A step needs a text.',
  'comment-empty': 'A comment needs a text.',
  'target-branch-invalid': 'This is not a valid branch name.',
  'target-branch-locked': 'The target branch can only change before the ticket starts.',
  'blocked-reason-not-blocked': 'A reason belongs to a blocked ticket; block the ticket first.',
};

// Text for a failed change of `ticket`; open dependencies are named.
export function ticketProblem(
  error: unknown,
  ticket: Pick<Ticket, 'key' | 'dependsOpen'>,
): string | null {
  if (error instanceof FieldConflict) {
    return `${error.label} changed in the meantime. Your text is kept; save again to replace it.`;
  }
  if (error instanceof ApiProblemError && START_FAILED.has(error.code)) {
    return `The run could not start: ${error.detail}`;
  }
  if (error instanceof ApiProblemError && WORK_REFUSED.has(error.code)) {
    return `The work cannot start: ${error.detail}`;
  }
  if (
    error instanceof ApiProblemError &&
    error.code.startsWith('plan-') &&
    PLANNING_MESSAGES[error.code] === undefined
  ) {
    return `The plan cannot start: ${error.detail}`;
  }
  const open = ticket.dependsOpen;
  const messages =
    open.length === 0
      ? TICKET_MESSAGES
      : {
          ...TICKET_MESSAGES,
          'dependency-open': `${ticket.key} waits on ${open.join(', ')}; finish those first.`,
        };
  return problemMessage(error, messages, 'Could not change the ticket.');
}

export function loadProblem(error: unknown): string | null {
  return problemMessage(error, TICKET_MESSAGES, 'Could not load the ticket.');
}

export function duplicateOf(error: unknown): string | null {
  if (error instanceof ApiProblemError && error.code === 'ticket-duplicate') return error.existing;
  return null;
}

export function createProblem(error: unknown): string | null {
  const existing = duplicateOf(error);
  if (existing !== null) return `An open ticket with this title already exists: ${existing}.`;
  return problemMessage(error, TICKET_MESSAGES, 'Could not create the ticket.');
}
