import { ApiProblemError } from './errors';

export interface ProblemFix {
  label: string;
  to: string;
}

export interface FixContext {
  boardId?: string | undefined;
}

export const CLAUDE_NOT_FOUND_MESSAGE = 'Claude Code was not found. Install it, then try again.';

const OPEN_ACCOUNTS: ProblemFix = { label: 'Open accounts', to: '/settings#accounts' };

const FIXES: Readonly<Record<string, ProblemFix>> = {
  'claude-not-found': { label: 'Set the Claude command', to: '/settings#dispatcher/claude' },
  'dispatch-no-account': OPEN_ACCOUNTS,
  'account-unavailable': OPEN_ACCOUNTS,
  'dispatch-profile-unknown': { label: 'Open profiles', to: '/settings#dispatcher/profiles' },
};

// A planning without a repository says plan-no-repo, a research board-repo-missing.
const NO_REPOSITORY = new Set(['board-repo-missing', 'plan-no-repo']);

function linkRepository(boardId: string | undefined): ProblemFix {
  const label = 'Link a repository';
  if (boardId === undefined) return { label, to: '/setup' };
  const query = new URLSearchParams({ board: boardId, repository: '1' });
  return { label, to: `/board?${query.toString()}` };
}

// The button that leads to the fix of a known problem; null for any other error.
export function problemFix(error: unknown, context: FixContext = {}): ProblemFix | null {
  if (!(error instanceof ApiProblemError)) return null;
  if (NO_REPOSITORY.has(error.code)) return linkRepository(context.boardId);
  return FIXES[error.code] ?? null;
}
