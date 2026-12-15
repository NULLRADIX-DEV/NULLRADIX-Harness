import { ApiProblemError } from './errors';

// The text for a missing Claude Code, shared by the places that start it.
export const CLAUDE_NOT_FOUND_MESSAGE = 'Claude Code was not found. Install it, then try again.';

// The same for the Codex CLI.
export const CODEX_NOT_FOUND_MESSAGE = 'Codex was not found. Install it, then try again.';

export type ProblemMessages = Readonly<Partial<Record<string, string>>>;

// Known codes get their own text, other client errors show the daemon's detail.
export function problemMessage(
  error: unknown,
  messages: ProblemMessages,
  fallback: string,
): string | null {
  if (!error) return null;
  if (!(error instanceof ApiProblemError)) return fallback;
  const known = messages[error.code];
  if (known !== undefined) return known;
  if (error.status < 500 && error.status !== 401) return error.detail;
  return fallback;
}
