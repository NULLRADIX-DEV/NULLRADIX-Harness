import { createContext, useCallback, useContext, useMemo, useState, type ReactNode } from 'react';
import { problemMessage } from '../../shared/api/problemMessage';
import { Button } from '../../shared/ui/Button';
import './dispatcher.css';

interface LateFailure {
  error: Error | null;
  report: (error: Error) => void;
  clear: () => void;
}

const LateFailureContext = createContext<LateFailure | null>(null);

// Lives as long as the signed-in layout; a new sign-in starts without an old failure.
export function LateFailureProvider({ children }: { children: ReactNode }) {
  const [error, setError] = useState<Error | null>(null);
  const clear = useCallback(() => {
    setError(null);
  }, []);
  const value = useMemo(() => ({ error, report: setError, clear }), [error, clear]);
  return <LateFailureContext value={value}>{children}</LateFailureContext>;
}

// Without the provider a failure after its view closed would vanish without a trace.
export function useLateFailure(): LateFailure {
  const late = useContext(LateFailureContext);
  if (late === null) throw new Error('useLateFailure needs a LateFailureProvider');
  return late;
}

// The failure of a dispatcher command whose view closed before the answer, on every page.
export function LateCommandFailure() {
  const { error, clear } = useLateFailure();
  const message = problemMessage(error, {}, 'The dispatcher request failed.');
  if (message === null) return null;
  return (
    <div className="late-failure" role="alert">
      <span>{message}</span>
      <Button variant="ghost" onClick={clear}>
        Dismiss
      </Button>
    </div>
  );
}
