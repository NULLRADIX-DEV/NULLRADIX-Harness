import { ApiProblemError } from '../../shared/api/errors';
import { problemMessage, type ProblemMessages } from '../../shared/api/problemMessage';

export const CONFLICT_MESSAGE =
  'The estimate changed in the meantime. It is up to date now; check it and try again.';

export const ESTIMATE_MESSAGES: ProblemMessages = {
  'estimate-needs-person': 'Only a person can do this, not an agent.',
  'estimate-running': 'An estimate of this ticket is running already.',
  'estimate-not-possible':
    'This ticket cannot be estimated now: the estimator is off, or the ticket is not planned or has no plan.',
  'estimate-not-ready': 'The estimate is not ready: it is running or belongs to an older plan.',
  'estimate-not-found': 'This ticket has no estimate yet.',
  'estimate-prompt-invalid': 'The texts of this ticket make no prompt. Shorten them and try again.',
  'version-conflict': CONFLICT_MESSAGE,
  'budget-reached': 'A budget is reached, so no new run starts. Release or raise it first.',
  'dispatch-no-account': 'No Claude account is free right now. Try again when a limit resets.',
  'dispatch-profile-unknown':
    'The planning profile is gone. Pick another one in the dispatcher settings.',
  'codex-unavailable': 'The estimator agent is Codex, which cannot run yet. Pick Claude instead.',
  'ticket-not-found': 'This ticket no longer exists.',
};

export type ConfirmField = 'level' | 'minutes' | 'mode';

const FIELDS: readonly ConfirmField[] = ['level', 'minutes', 'mode'];

export type ConfirmProblems = Partial<Record<ConfirmField, string>>;

function isField(name: string): name is ConfirmField {
  return (FIELDS as readonly string[]).includes(name);
}

// The refused fields a confirm names.
export function confirmFields(error: unknown): ConfirmProblems {
  if (!(error instanceof ApiProblemError)) return {};
  const found: ConfirmProblems = {};
  for (const issue of error.fields) {
    if (isField(issue.field)) found[issue.field] ??= issue.message;
  }
  return found;
}

// The message no field shows.
export function confirmProblem(error: unknown, fields: ConfirmProblems): string | null {
  if (!error || Object.keys(fields).length > 0) return null;
  return problemMessage(error, ESTIMATE_MESSAGES, 'Could not confirm the estimate.');
}
