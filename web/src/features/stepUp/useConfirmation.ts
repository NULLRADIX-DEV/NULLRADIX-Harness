import { useQuery } from '@tanstack/react-query';
import { ApiProblemError } from '../../shared/api/errors';
import { useNow } from '../../shared/lib/useNow';
import { sessionQuery } from '../session/queries';
import { stepUpSettingQuery } from './queries';

// The daemon asked for a confirmation before it changed something.
export function askedForConfirmation(error: unknown): boolean {
  return error instanceof ApiProblemError && error.code === 'step-up-required';
}

// Whether this session is confirmed, and whether a change would still need it.
export function useConfirmation() {
  const session = useQuery(sessionQuery());
  const setting = useQuery(stepUpSettingQuery());
  const until = session.data?.elevatedUntil ?? null;
  const now = useNow(until !== null);
  const confirmed = until !== null && until > now;
  const needsConfirmation =
    (setting.data?.required ?? true) && session.data !== undefined && !confirmed;
  return { confirmed, needsConfirmation };
}
